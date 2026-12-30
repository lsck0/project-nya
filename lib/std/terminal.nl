//! The terminal: the standard streams, and the screen behind them as a grid of cells with keys, mouse, pastes, images
//! and the clipboard, for a program that draws its interface in text. The grid is drawn whole each frame and only what
//! changed is sent, so an idle program writes nothing. While it is open, what anything else prints is held back and
//! comes after it, since a line written into the screen would tear it.
//!
//! ```nya
//! let mut screen := terminal.Terminal.open(.{ is_alternate_screen = true })!;
//! defer screen.close();
//! let mut room: terminal.Event[terminal.EVENTS_MAX] = .{};
//! while is_running limit none {
//!     for event in screen.poll(room[..]) {
//!         handle(event);
//!     }
//!     screen.clear();
//!     draw(&mut screen);
//!     screen.present();
//! }
//! ```
scope terminal;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const build := scope "std/build";
const convert := scope "std/convert";
const encoding := scope "std/encoding";
const io := scope "std/io";
const linux := scope "std/os/linux/terminal";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const signal := scope "std/platform/signal";
const storage := scope "std/memory";
const text := scope "std/text";
const thread := scope "std/thread";
const windows := scope "std/os/windows/terminal";

/// The widest grid held: a display of 3840 pixels at 10 a cell is 384 wide. More is not drawn.
pub const COLUMNS_MAX: u64 = 400;

/// 2160 pixels at 18 a row are 120.
pub const ROWS_MAX: u64 = 120;

const CELLS_MAX: u64 = COLUMNS_MAX * ROWS_MAX;

/// Room for the events of one `poll`. A poll with less leaves the rest to the next one.
pub const EVENTS_MAX: u64 = 128;

/// The most of a paste in one event. A longer one comes as several, each of whole characters. The answer of the
/// clipboard is dropped past it.
pub const PASTE_BYTES_MAX: u64 = 4096;

/// Read from the terminal in one poll. A key is at most 8 and a mouse report 16.
const READ_BYTES_MAX: u64 = 4096;

/// What a poll decodes: the paste the last one left at most, then a read.
const RECEIVED_BYTES_MAX: u64 = PASTE_BYTES_MAX + READ_BYTES_MAX;

/// An unfinished sequence as long as this never ends. The longest decoded has 20 bytes.
const SEQUENCE_BYTES_MAX: u64 = 32;

/// Sent at once. A whole repaint of 200 by 50 cells is about 400 KiB.
const WRITE_BYTES_MAX: u64 = 65536;

/// What the rest of the program may print while a screen is open. Past it the newest is dropped and counted.
const HELD_BYTES_MAX: u64 = 1048576;

/// A cell in the pixels a window is laid out in, so that one layout serves both.
pub const CELL_WIDTH_PIXELS: u32 = 8;
pub const CELL_HEIGHT_PIXELS: u32 = 16;

/// 1920 by 1080, which is 11 MiB on its way and more than a terminal draws in a frame.
pub const IMAGE_PIXELS_MAX: u64 = 2073600;

/// 4096 characters of base64, which the protocol of images asks for in each part.
const IMAGE_PART_BYTES: u64 = 3072;

/// The widest unchanged gap considered for writing again instead of moving over it.
const GAP_CELLS_MAX: u64 = 8;

/// No parameter of a sequence has more digits.
const PARAMETER_DIGITS_MAX: u64 = 5;

/// A mouse report has three, and no decoded sequence more.
const PARAMETERS_MAX: u64 = 4;

/// Where the planes of emoji and symbols start, whose width terminals disagree on.
const EMOJI_FIRST: u32 = 0x1F000;

const ESCAPE: u8 = '\x1B';
const BELL: u8 = '\x07';

const PASTE_BEGIN := "\x1B[200~";
const PASTE_END := "\x1B[201~";
const CLIPBOARD_REPLY := "52;";

// The streams.

pub const Stream := enum u8 {
    output;
    error_output;
};

pub const Size := struct {
    columns: u64;
    rows: u64;
};

pub const Operation := enum u8 {
    read;
    write;
    raw_mode;
};

pub const Failure := struct {
    operation: Operation;
    /// The system's own number for the reason.
    code: s32;
};

pub const Failure.exit_code: u8 = 74;

/// The state of the terminal before raw mode, in the system's own form.
pub const Saved := struct {
    words: u32[16] = .{};
};

/// What `context.input` points at.
@synchronizes
pub const Input := struct {
    /// Waits for bytes and returns how many it moved, 0 at the end.
    read: fn(table: *mut Input, into: Slice(*mut u8)) -> Result(u64, Failure);
    /// Only the bytes that are there now, 0 for none. On a console of Windows keys arrive as the sequences of xterm.
    read_waiting: fn(table: *mut Input, into: Slice(*mut u8)) -> u64;
    is_terminal: fn(table: *mut Input) -> b8;
    /// Every key at once and unechoed, Ctrl and C among them.
    raw_begin: fn(table: *mut Input) -> Result(Saved, Failure);
    raw_end: fn(table: *mut Input, saved: *Saved);
    /// The first half of a character a console of Windows gives in two records.
    surrogate: u16 = 0;
    /// What `io.input` read and nobody took yet.
    reading: io.Input = .{};
    /// The table this one wraps.
    inner: ?*mut Input = .none;
    /// What a table that stands in for the system's keeps, as a simulated one of `std/sim`.
    state: ?meta.Any = .none;
};

/// What `context.output` points at, for both standard output and standard error.
@synchronizes
pub const Output := struct {
    /// Writes some of `bytes`, at least one, and returns how many. It waits for a slow reader, two seconds at most
    /// where another program set the stream not to wait.
    write: fn(table: *mut Output, stream: Stream, bytes: Slice(*u8)) -> Result(u64, Failure);
    is_terminal: fn(table: *mut Output, stream: Stream) -> b8;
    /// Of the terminal behind standard output, `.none` where it does not say.
    size: fn(table: *mut Output) -> ?Size;
    /// The table this one wraps.
    inner: ?*mut Output = .none;
    /// What a table that stands in for the system's keeps, as a simulated one of `std/sim`.
    state: ?meta.Any = .none;

    /// The screen that is open, whose `Output.print` holds back what others print.
    screen: ?*mut State = .none;
    /// Whether it holds back what is printed now, so that nobody takes the lock after a crash gave the terminal back.
    is_held: atomic.Atomic(b8) = .{};
    /// Which streams the screen holds back, bit 0 for standard output and bit 1 for standard error: those that were
    /// terminals when it opened, which cannot change meanwhile, so no print asks the system.
    held_streams: atomic.Atomic(u32) = .{};
    held_lock: thread.SpinLock = .{};
    /// What was printed and not yet sent.
    streams: io.Streams = .{};
};

/// The input of the machine the program runs on, which a program starts with in `context.input`.
pub const system_input := fn() -> Input {
    return switch build.target.os {
        case .linux, .android: {
            .{
                read = linux.read,
                read_waiting = linux.read_waiting,
                is_terminal = linux.input_is_terminal,
                raw_begin = linux.raw_begin,
                raw_end = linux.raw_end,
            }
        };
        case .windows: {
            .{
                read = windows.read,
                read_waiting = windows.read_waiting,
                is_terminal = windows.input_is_terminal,
                raw_begin = windows.raw_begin,
                raw_end = windows.raw_end,
            }
        };
        case .none, .web: { unimplemented("this target has no input table") };
    };
};

/// The output of the machine the program runs on, which a program starts with in `context.output`.
pub const system_output := fn() -> Output {
    return switch build.target.os {
        case .linux, .android: {
            .{ write = linux.write, is_terminal = linux.output_is_terminal, size = linux.size }
        };
        case .windows: {
            .{ write = windows.write, is_terminal = windows.output_is_terminal, size = windows.size }
        };
        case .none, .web: { unimplemented("this target has no output table") };
    };
};

/// Writes all of `bytes`, past what a screen holds back.
pub const write_all := fn(output: *mut Output, stream: Stream, bytes: Slice(*u8)) -> Result(void, Failure) {
    let mut written: u64 = 0;
    while written < bytes.count limit iterations bytes.count {
        written += output.write(stream, bytes[written..])!;
    }
};

/// `body` with `held_lock`. The log prints, too, and so no thread of a simulation is switched away with the lock.
const Output.locked := fn(output: *mut Output, $body: fn() -> $R) -> R {
    with context.thread.is_looking = true {
        output.held_lock.acquire();
        defer output.held_lock.release();
        return body();
    }
};

const Output.is_stream_held := fn(output: *Output, stream: Stream) -> b8 {
    let bit: u32 = if stream == .output { 1 } else { 2 };
    return (output.held_streams.load(.acquire) & bit) != 0;
};

/// The streams of `output` that are terminals, as `Output.held_streams` has them.
const held_streams_of := fn(output: *mut Output) -> u32 {
    let mut streams: u32 = 0;
    if output.is_terminal(.output) {
        streams |= 1;
    }
    if output.is_terminal(.error_output) {
        streams |= 2;
    }
    return streams;
};

/// Writes all of `bytes`, which is what `std/io` and the log print through. While a screen is open on the terminal the
/// stream goes to, they are held and written when it closes.
pub const Output.print := fn(output: *mut Output, stream: Stream, bytes: Slice(*u8)) -> Result(void, Failure) {
    if output.is_held.load(.acquire) and output.is_stream_held(stream) {
        let is_kept := output.locked(
            fn[output, stream, bytes]() {
                return if let .some(state) := output.screen { state.hold(stream, bytes) } else { false };
            },
        );
        if is_kept {
            return .value(.{});
        }
    }
    return write_all(output, stream, bytes);
};

/// Whether to print in colour: as `flag` says, the program's own option, else not under `NO_COLOR`, else always under
/// `FORCE_COLOR`, else where the stream is a terminal, R-317. A variable set to nothing says nothing.
pub const color := fn(stream: Stream, flag: ?b8 = .none) -> b8 {
    if let .some(is_wanted) := flag {
        return is_wanted;
    }
    if variable("NO_COLOR").count > 0 {
        return false;
    }
    return variable("FORCE_COLOR").count > 0 or context.output.is_terminal(stream);
};

const variable := fn(name: String) -> String {
    return context.environment.variable(name).or("");
};

// Colour.

pub const Color := struct {
    red: u8 = 0;
    green: u8 = 0;
    blue: u8 = 0;
};

/// From parts between 0 and 1, brought into that range.
pub const Color.from_linear := fn(red: f32, green: f32, blue: f32) -> Color {
    return .{ red = part_of(red), green = part_of(green), blue = part_of(blue) };
};

const part_of := fn(value: f32) -> u8 {
    return convert.round_nearest(u8, math.min(math.max(value, 0.0), 1.0) * 255.0);
};

/// How much colour reaches the screen. Cells hold all of it, and only what is sent is brought down to this.
pub const ColorDepth := enum u8 {
    /// None: the terminal is dumb, `NO_COLOR` is set, or there is no terminal. Attributes still show.
    none;
    /// The eight of the first terminals, dim and bright.
    sixteen;
    /// xterm's: a cube of six steps to a side and 24 greys.
    palette;
    /// All 24 bits.
    full;
};

pub const ColorDepth.text := fn(depth: ColorDepth) -> String {
    return switch depth {
        case .none: { "no colour" };
        case .sixteen: { "16 colours" };
        case .palette: { "256 colours" };
        case .full: { "24 bit colour" };
    };
};

/// xterm's first sixteen, which most terminals start from.
const SIXTEEN: Color[16] = .{
    .{ red = 0x00, green = 0x00, blue = 0x00 },
    .{ red = 0xCD, green = 0x00, blue = 0x00 },
    .{ red = 0x00, green = 0xCD, blue = 0x00 },
    .{ red = 0xCD, green = 0xCD, blue = 0x00 },
    .{ red = 0x00, green = 0x00, blue = 0xEE },
    .{ red = 0xCD, green = 0x00, blue = 0xCD },
    .{ red = 0x00, green = 0xCD, blue = 0xCD },
    .{ red = 0xE5, green = 0xE5, blue = 0xE5 },
    .{ red = 0x7F, green = 0x7F, blue = 0x7F },
    .{ red = 0xFF, green = 0x00, blue = 0x00 },
    .{ red = 0x00, green = 0xFF, blue = 0x00 },
    .{ red = 0xFF, green = 0xFF, blue = 0x00 },
    .{ red = 0x5C, green = 0x5C, blue = 0xFF },
    .{ red = 0xFF, green = 0x00, blue = 0xFF },
    .{ red = 0x00, green = 0xFF, blue = 0xFF },
    .{ red = 0xFF, green = 0xFF, blue = 0xFF },
};

const CUBE_LEVELS: u8[6] = .{ 0, 95, 135, 175, 215, 255 };

const GREY_FIRST: u32 = 8;
const GREY_STEP: u32 = 10;

/// The square of how far two colours are apart, which orders them as the distance does.
const distance := fn(left: Color, right: Color) -> u32 {
    return square_apart(left.red, right.red)
        + square_apart(left.green, right.green)
        + square_apart(left.blue, right.blue);
};

const square_apart := fn(left: u8, right: u8) -> u32 {
    let apart: u32 = math.max(left, right) - math.min(left, right);
    return apart * apart;
};

/// The nearest of the sixteen.
const sixteen_index := fn(wanted: Color) -> u32 {
    let mut best: u32 = 0;
    for index in 1 .. SIXTEEN.count {
        if distance(wanted, SIXTEEN[index]) < distance(wanted, SIXTEEN[best]) {
            best = convert.exact(u32, index);
        }
    }
    return best;
};

const cube_step := fn(part: u8) -> u32 {
    let mut best: u32 = 0;
    for index in 1 .. CUBE_LEVELS.count {
        if square_apart(part, CUBE_LEVELS[index]) < square_apart(part, CUBE_LEVELS[best]) {
            best = convert.exact(u32, index);
        }
    }
    return best;
};

/// The nearest of the 256, of the cube or of the greys. A dark colour with a tint lies between the black of the cube
/// and its next step, and only the greys have one near it.
const palette_index := fn(wanted: Color) -> u32 {
    let red := cube_step(wanted.red);
    let green := cube_step(wanted.green);
    let blue := cube_step(wanted.blue);
    let cube: Color = .{ red = CUBE_LEVELS[red], green = CUBE_LEVELS[green], blue = CUBE_LEVELS[blue] };

    let mean := (u32.(wanted.red) + wanted.green + wanted.blue) / 3;
    let grey_step := math.min((math.subtract_saturate(mean, GREY_FIRST) + GREY_STEP / 2) / GREY_STEP, 23);
    let level := convert.exact(u8, GREY_FIRST + grey_step * GREY_STEP);
    let grey: Color = .{ red = level, green = level, blue = level };
    if distance(wanted, grey) < distance(wanted, cube) {
        return 232 + grey_step;
    }
    return 16 + 36 * red + 6 * green + blue;
};

// The width of characters.
//
// Both tables are made from Unicode 16.0, for the characters from U+0300 on, by these rules in this order:
//
// 1. Two cells for U+115F, the blank consonant of Hangul, and one for a Prepended_Concatenation_Mark of PropList.txt,
//    the signs of Arabic, Syriac and Kaithi that stand over a number and are drawn.
// 2. None for the vowels and finals of Hangul, U+1160 to U+11FF and U+D7B0 to U+D7FB, which join the consonant before
//    them; for the general categories Mn, Me and Cf of UnicodeData.txt; and for Default_Ignorable_Code_Point of
//    DerivedCoreProperties.txt.
// 3. Two for W and F of EastAsianWidth.txt, which has planes 2 and 3 as W up to U+2FFFD and U+3FFFD.
// 4. One for any other, also where that file says A, ambiguous.
//
// Neighbouring ranges are joined over a gap of less than 64 characters of which Unicode has given out none.

/// The ranges, both ends included and in order, that a terminal draws two cells wide.
const WIDE: Slice(*u32[2]) = .{
    .{ 0x1100, 0x115F },
    .{ 0x231A, 0x231B },
    .{ 0x2329, 0x232A },
    .{ 0x23E9, 0x23EC },
    .{ 0x23F0, 0x23F0 },
    .{ 0x23F3, 0x23F3 },
    .{ 0x25FD, 0x25FE },
    .{ 0x2614, 0x2615 },
    .{ 0x2630, 0x2637 },
    .{ 0x2648, 0x2653 },
    .{ 0x267F, 0x267F },
    .{ 0x268A, 0x268F },
    .{ 0x2693, 0x2693 },
    .{ 0x26A1, 0x26A1 },
    .{ 0x26AA, 0x26AB },
    .{ 0x26BD, 0x26BE },
    .{ 0x26C4, 0x26C5 },
    .{ 0x26CE, 0x26CE },
    .{ 0x26D4, 0x26D4 },
    .{ 0x26EA, 0x26EA },
    .{ 0x26F2, 0x26F3 },
    .{ 0x26F5, 0x26F5 },
    .{ 0x26FA, 0x26FA },
    .{ 0x26FD, 0x26FD },
    .{ 0x2705, 0x2705 },
    .{ 0x270A, 0x270B },
    .{ 0x2728, 0x2728 },
    .{ 0x274C, 0x274C },
    .{ 0x274E, 0x274E },
    .{ 0x2753, 0x2755 },
    .{ 0x2757, 0x2757 },
    .{ 0x2795, 0x2797 },
    .{ 0x27B0, 0x27B0 },
    .{ 0x27BF, 0x27BF },
    .{ 0x2B1B, 0x2B1C },
    .{ 0x2B50, 0x2B50 },
    .{ 0x2B55, 0x2B55 },
    .{ 0x2E80, 0x3029 },
    .{ 0x302E, 0x303E },
    .{ 0x3041, 0x3096 },
    .{ 0x309B, 0x3163 },
    .{ 0x3165, 0x3247 },
    .{ 0x3250, 0xA4C6 },
    .{ 0xA960, 0xA97C },
    .{ 0xAC00, 0xD7A3 },
    .{ 0xF900, 0xFAFF },
    .{ 0xFE10, 0xFE19 },
    .{ 0xFE30, 0xFE6B },
    .{ 0xFF01, 0xFF60 },
    .{ 0xFFE0, 0xFFE6 },
    .{ 0x16FE0, 0x16FE3 },
    .{ 0x16FF0, 0x18D08 },
    .{ 0x1AFF0, 0x1B2FB },
    .{ 0x1D300, 0x1D376 },
    .{ 0x1F004, 0x1F004 },
    .{ 0x1F0CF, 0x1F0CF },
    .{ 0x1F18E, 0x1F18E },
    .{ 0x1F191, 0x1F19A },
    .{ 0x1F200, 0x1F265 },
    .{ 0x1F300, 0x1F320 },
    .{ 0x1F32D, 0x1F335 },
    .{ 0x1F337, 0x1F37C },
    .{ 0x1F37E, 0x1F393 },
    .{ 0x1F3A0, 0x1F3CA },
    .{ 0x1F3CF, 0x1F3D3 },
    .{ 0x1F3E0, 0x1F3F0 },
    .{ 0x1F3F4, 0x1F3F4 },
    .{ 0x1F3F8, 0x1F43E },
    .{ 0x1F440, 0x1F440 },
    .{ 0x1F442, 0x1F4FC },
    .{ 0x1F4FF, 0x1F53D },
    .{ 0x1F54B, 0x1F54E },
    .{ 0x1F550, 0x1F567 },
    .{ 0x1F57A, 0x1F57A },
    .{ 0x1F595, 0x1F596 },
    .{ 0x1F5A4, 0x1F5A4 },
    .{ 0x1F5FB, 0x1F64F },
    .{ 0x1F680, 0x1F6C5 },
    .{ 0x1F6CC, 0x1F6CC },
    .{ 0x1F6D0, 0x1F6D2 },
    .{ 0x1F6D5, 0x1F6DF },
    .{ 0x1F6EB, 0x1F6EC },
    .{ 0x1F6F4, 0x1F6FC },
    .{ 0x1F7E0, 0x1F7F0 },
    .{ 0x1F90C, 0x1F93A },
    .{ 0x1F93C, 0x1F945 },
    .{ 0x1F947, 0x1F9FF },
    .{ 0x1FA70, 0x1FAF8 },
    .{ 0x20000, 0x3FFFD },
};

/// Those drawn in no cell of their own.
const ZERO_WIDTH: Slice(*u32[2]) = .{
    .{ 0x0300, 0x036F },
    .{ 0x0483, 0x0489 },
    .{ 0x0591, 0x05BD },
    .{ 0x05BF, 0x05BF },
    .{ 0x05C1, 0x05C2 },
    .{ 0x05C4, 0x05C5 },
    .{ 0x05C7, 0x05C7 },
    .{ 0x0610, 0x061A },
    .{ 0x061C, 0x061C },
    .{ 0x064B, 0x065F },
    .{ 0x0670, 0x0670 },
    .{ 0x06D6, 0x06DC },
    .{ 0x06DF, 0x06E4 },
    .{ 0x06E7, 0x06E8 },
    .{ 0x06EA, 0x06ED },
    .{ 0x0711, 0x0711 },
    .{ 0x0730, 0x074A },
    .{ 0x07A6, 0x07B0 },
    .{ 0x07EB, 0x07F3 },
    .{ 0x07FD, 0x07FD },
    .{ 0x0816, 0x0819 },
    .{ 0x081B, 0x0823 },
    .{ 0x0825, 0x0827 },
    .{ 0x0829, 0x082D },
    .{ 0x0859, 0x085B },
    .{ 0x0897, 0x089F },
    .{ 0x08CA, 0x08E1 },
    .{ 0x08E3, 0x0902 },
    .{ 0x093A, 0x093A },
    .{ 0x093C, 0x093C },
    .{ 0x0941, 0x0948 },
    .{ 0x094D, 0x094D },
    .{ 0x0951, 0x0957 },
    .{ 0x0962, 0x0963 },
    .{ 0x0981, 0x0981 },
    .{ 0x09BC, 0x09BC },
    .{ 0x09C1, 0x09C4 },
    .{ 0x09CD, 0x09CD },
    .{ 0x09E2, 0x09E3 },
    .{ 0x09FE, 0x0A02 },
    .{ 0x0A3C, 0x0A3C },
    .{ 0x0A41, 0x0A51 },
    .{ 0x0A70, 0x0A71 },
    .{ 0x0A75, 0x0A75 },
    .{ 0x0A81, 0x0A82 },
    .{ 0x0ABC, 0x0ABC },
    .{ 0x0AC1, 0x0AC8 },
    .{ 0x0ACD, 0x0ACD },
    .{ 0x0AE2, 0x0AE3 },
    .{ 0x0AFA, 0x0B01 },
    .{ 0x0B3C, 0x0B3C },
    .{ 0x0B3F, 0x0B3F },
    .{ 0x0B41, 0x0B44 },
    .{ 0x0B4D, 0x0B56 },
    .{ 0x0B62, 0x0B63 },
    .{ 0x0B82, 0x0B82 },
    .{ 0x0BC0, 0x0BC0 },
    .{ 0x0BCD, 0x0BCD },
    .{ 0x0C00, 0x0C00 },
    .{ 0x0C04, 0x0C04 },
    .{ 0x0C3C, 0x0C3C },
    .{ 0x0C3E, 0x0C40 },
    .{ 0x0C46, 0x0C56 },
    .{ 0x0C62, 0x0C63 },
    .{ 0x0C81, 0x0C81 },
    .{ 0x0CBC, 0x0CBC },
    .{ 0x0CBF, 0x0CBF },
    .{ 0x0CC6, 0x0CC6 },
    .{ 0x0CCC, 0x0CCD },
    .{ 0x0CE2, 0x0CE3 },
    .{ 0x0D00, 0x0D01 },
    .{ 0x0D3B, 0x0D3C },
    .{ 0x0D41, 0x0D44 },
    .{ 0x0D4D, 0x0D4D },
    .{ 0x0D62, 0x0D63 },
    .{ 0x0D81, 0x0D81 },
    .{ 0x0DCA, 0x0DCA },
    .{ 0x0DD2, 0x0DD6 },
    .{ 0x0E31, 0x0E31 },
    .{ 0x0E34, 0x0E3A },
    .{ 0x0E47, 0x0E4E },
    .{ 0x0EB1, 0x0EB1 },
    .{ 0x0EB4, 0x0EBC },
    .{ 0x0EC8, 0x0ECE },
    .{ 0x0F18, 0x0F19 },
    .{ 0x0F35, 0x0F35 },
    .{ 0x0F37, 0x0F37 },
    .{ 0x0F39, 0x0F39 },
    .{ 0x0F71, 0x0F7E },
    .{ 0x0F80, 0x0F84 },
    .{ 0x0F86, 0x0F87 },
    .{ 0x0F8D, 0x0FBC },
    .{ 0x0FC6, 0x0FC6 },
    .{ 0x102D, 0x1030 },
    .{ 0x1032, 0x1037 },
    .{ 0x1039, 0x103A },
    .{ 0x103D, 0x103E },
    .{ 0x1058, 0x1059 },
    .{ 0x105E, 0x1060 },
    .{ 0x1071, 0x1074 },
    .{ 0x1082, 0x1082 },
    .{ 0x1085, 0x1086 },
    .{ 0x108D, 0x108D },
    .{ 0x109D, 0x109D },
    .{ 0x1160, 0x11FF },
    .{ 0x135D, 0x135F },
    .{ 0x1712, 0x1714 },
    .{ 0x1732, 0x1733 },
    .{ 0x1752, 0x1753 },
    .{ 0x1772, 0x1773 },
    .{ 0x17B4, 0x17B5 },
    .{ 0x17B7, 0x17BD },
    .{ 0x17C6, 0x17C6 },
    .{ 0x17C9, 0x17D3 },
    .{ 0x17DD, 0x17DD },
    .{ 0x180B, 0x180F },
    .{ 0x1885, 0x1886 },
    .{ 0x18A9, 0x18A9 },
    .{ 0x1920, 0x1922 },
    .{ 0x1927, 0x1928 },
    .{ 0x1932, 0x1932 },
    .{ 0x1939, 0x193B },
    .{ 0x1A17, 0x1A18 },
    .{ 0x1A1B, 0x1A1B },
    .{ 0x1A56, 0x1A56 },
    .{ 0x1A58, 0x1A60 },
    .{ 0x1A62, 0x1A62 },
    .{ 0x1A65, 0x1A6C },
    .{ 0x1A73, 0x1A7F },
    .{ 0x1AB0, 0x1B03 },
    .{ 0x1B34, 0x1B34 },
    .{ 0x1B36, 0x1B3A },
    .{ 0x1B3C, 0x1B3C },
    .{ 0x1B42, 0x1B42 },
    .{ 0x1B6B, 0x1B73 },
    .{ 0x1B80, 0x1B81 },
    .{ 0x1BA2, 0x1BA5 },
    .{ 0x1BA8, 0x1BA9 },
    .{ 0x1BAB, 0x1BAD },
    .{ 0x1BE6, 0x1BE6 },
    .{ 0x1BE8, 0x1BE9 },
    .{ 0x1BED, 0x1BED },
    .{ 0x1BEF, 0x1BF1 },
    .{ 0x1C2C, 0x1C33 },
    .{ 0x1C36, 0x1C37 },
    .{ 0x1CD0, 0x1CD2 },
    .{ 0x1CD4, 0x1CE0 },
    .{ 0x1CE2, 0x1CE8 },
    .{ 0x1CED, 0x1CED },
    .{ 0x1CF4, 0x1CF4 },
    .{ 0x1CF8, 0x1CF9 },
    .{ 0x1DC0, 0x1DFF },
    .{ 0x200B, 0x200F },
    .{ 0x202A, 0x202E },
    .{ 0x2060, 0x206F },
    .{ 0x20D0, 0x20F0 },
    .{ 0x2CEF, 0x2CF1 },
    .{ 0x2D7F, 0x2D7F },
    .{ 0x2DE0, 0x2DFF },
    .{ 0x302A, 0x302D },
    .{ 0x3099, 0x309A },
    .{ 0x3164, 0x3164 },
    .{ 0xA66F, 0xA672 },
    .{ 0xA674, 0xA67D },
    .{ 0xA69E, 0xA69F },
    .{ 0xA6F0, 0xA6F1 },
    .{ 0xA802, 0xA802 },
    .{ 0xA806, 0xA806 },
    .{ 0xA80B, 0xA80B },
    .{ 0xA825, 0xA826 },
    .{ 0xA82C, 0xA82C },
    .{ 0xA8C4, 0xA8C5 },
    .{ 0xA8E0, 0xA8F1 },
    .{ 0xA8FF, 0xA8FF },
    .{ 0xA926, 0xA92D },
    .{ 0xA947, 0xA951 },
    .{ 0xA980, 0xA982 },
    .{ 0xA9B3, 0xA9B3 },
    .{ 0xA9B6, 0xA9B9 },
    .{ 0xA9BC, 0xA9BD },
    .{ 0xA9E5, 0xA9E5 },
    .{ 0xAA29, 0xAA2E },
    .{ 0xAA31, 0xAA32 },
    .{ 0xAA35, 0xAA36 },
    .{ 0xAA43, 0xAA43 },
    .{ 0xAA4C, 0xAA4C },
    .{ 0xAA7C, 0xAA7C },
    .{ 0xAAB0, 0xAAB0 },
    .{ 0xAAB2, 0xAAB4 },
    .{ 0xAAB7, 0xAAB8 },
    .{ 0xAABE, 0xAABF },
    .{ 0xAAC1, 0xAAC1 },
    .{ 0xAAEC, 0xAAED },
    .{ 0xAAF6, 0xAAF6 },
    .{ 0xABE5, 0xABE5 },
    .{ 0xABE8, 0xABE8 },
    .{ 0xABED, 0xABED },
    .{ 0xD7B0, 0xD7FB },
    .{ 0xFB1E, 0xFB1E },
    .{ 0xFE00, 0xFE0F },
    .{ 0xFE20, 0xFE2F },
    .{ 0xFEFF, 0xFEFF },
    .{ 0xFFA0, 0xFFA0 },
    .{ 0xFFF0, 0xFFFB },
    .{ 0x101FD, 0x101FD },
    .{ 0x102E0, 0x102E0 },
    .{ 0x10376, 0x1037A },
    .{ 0x10A01, 0x10A0F },
    .{ 0x10A38, 0x10A3F },
    .{ 0x10AE5, 0x10AE6 },
    .{ 0x10D24, 0x10D27 },
    .{ 0x10D69, 0x10D6D },
    .{ 0x10EAB, 0x10EAC },
    .{ 0x10EFC, 0x10EFF },
    .{ 0x10F46, 0x10F50 },
    .{ 0x10F82, 0x10F85 },
    .{ 0x11001, 0x11001 },
    .{ 0x11038, 0x11046 },
    .{ 0x11070, 0x11070 },
    .{ 0x11073, 0x11074 },
    .{ 0x1107F, 0x11081 },
    .{ 0x110B3, 0x110B6 },
    .{ 0x110B9, 0x110BA },
    .{ 0x110C2, 0x110C2 },
    .{ 0x11100, 0x11102 },
    .{ 0x11127, 0x1112B },
    .{ 0x1112D, 0x11134 },
    .{ 0x11173, 0x11173 },
    .{ 0x11180, 0x11181 },
    .{ 0x111B6, 0x111BE },
    .{ 0x111C9, 0x111CC },
    .{ 0x111CF, 0x111CF },
    .{ 0x1122F, 0x11231 },
    .{ 0x11234, 0x11234 },
    .{ 0x11236, 0x11237 },
    .{ 0x1123E, 0x1123E },
    .{ 0x11241, 0x11241 },
    .{ 0x112DF, 0x112DF },
    .{ 0x112E3, 0x112EA },
    .{ 0x11300, 0x11301 },
    .{ 0x1133B, 0x1133C },
    .{ 0x11340, 0x11340 },
    .{ 0x11366, 0x11374 },
    .{ 0x113BB, 0x113C0 },
    .{ 0x113CE, 0x113CE },
    .{ 0x113D0, 0x113D0 },
    .{ 0x113D2, 0x113D2 },
    .{ 0x113E1, 0x113E2 },
    .{ 0x11438, 0x1143F },
    .{ 0x11442, 0x11444 },
    .{ 0x11446, 0x11446 },
    .{ 0x1145E, 0x1145E },
    .{ 0x114B3, 0x114B8 },
    .{ 0x114BA, 0x114BA },
    .{ 0x114BF, 0x114C0 },
    .{ 0x114C2, 0x114C3 },
    .{ 0x115B2, 0x115B5 },
    .{ 0x115BC, 0x115BD },
    .{ 0x115BF, 0x115C0 },
    .{ 0x115DC, 0x115DD },
    .{ 0x11633, 0x1163A },
    .{ 0x1163D, 0x1163D },
    .{ 0x1163F, 0x11640 },
    .{ 0x116AB, 0x116AB },
    .{ 0x116AD, 0x116AD },
    .{ 0x116B0, 0x116B5 },
    .{ 0x116B7, 0x116B7 },
    .{ 0x1171D, 0x1171D },
    .{ 0x1171F, 0x1171F },
    .{ 0x11722, 0x11725 },
    .{ 0x11727, 0x1172B },
    .{ 0x1182F, 0x11837 },
    .{ 0x11839, 0x1183A },
    .{ 0x1193B, 0x1193C },
    .{ 0x1193E, 0x1193E },
    .{ 0x11943, 0x11943 },
    .{ 0x119D4, 0x119DB },
    .{ 0x119E0, 0x119E0 },
    .{ 0x11A01, 0x11A0A },
    .{ 0x11A33, 0x11A38 },
    .{ 0x11A3B, 0x11A3E },
    .{ 0x11A47, 0x11A47 },
    .{ 0x11A51, 0x11A56 },
    .{ 0x11A59, 0x11A5B },
    .{ 0x11A8A, 0x11A96 },
    .{ 0x11A98, 0x11A99 },
    .{ 0x11C30, 0x11C3D },
    .{ 0x11C3F, 0x11C3F },
    .{ 0x11C92, 0x11CA7 },
    .{ 0x11CAA, 0x11CB0 },
    .{ 0x11CB2, 0x11CB3 },
    .{ 0x11CB5, 0x11CB6 },
    .{ 0x11D31, 0x11D45 },
    .{ 0x11D47, 0x11D47 },
    .{ 0x11D90, 0x11D91 },
    .{ 0x11D95, 0x11D95 },
    .{ 0x11D97, 0x11D97 },
    .{ 0x11EF3, 0x11EF4 },
    .{ 0x11F00, 0x11F01 },
    .{ 0x11F36, 0x11F3A },
    .{ 0x11F40, 0x11F40 },
    .{ 0x11F42, 0x11F42 },
    .{ 0x11F5A, 0x11F5A },
    .{ 0x13430, 0x13440 },
    .{ 0x13447, 0x13455 },
    .{ 0x1611E, 0x16129 },
    .{ 0x1612D, 0x1612F },
    .{ 0x16AF0, 0x16AF4 },
    .{ 0x16B30, 0x16B36 },
    .{ 0x16F4F, 0x16F4F },
    .{ 0x16F8F, 0x16F92 },
    .{ 0x16FE4, 0x16FE4 },
    .{ 0x1BC9D, 0x1BC9E },
    .{ 0x1BCA0, 0x1BCA3 },
    .{ 0x1CF00, 0x1CF46 },
    .{ 0x1D167, 0x1D169 },
    .{ 0x1D173, 0x1D182 },
    .{ 0x1D185, 0x1D18B },
    .{ 0x1D1AA, 0x1D1AD },
    .{ 0x1D242, 0x1D244 },
    .{ 0x1DA00, 0x1DA36 },
    .{ 0x1DA3B, 0x1DA6C },
    .{ 0x1DA75, 0x1DA75 },
    .{ 0x1DA84, 0x1DA84 },
    .{ 0x1DA9B, 0x1DAAF },
    .{ 0x1E000, 0x1E02A },
    .{ 0x1E08F, 0x1E08F },
    .{ 0x1E130, 0x1E136 },
    .{ 0x1E2AE, 0x1E2AE },
    .{ 0x1E2EC, 0x1E2EF },
    .{ 0x1E4EC, 0x1E4EF },
    .{ 0x1E5EE, 0x1E5EF },
    .{ 0x1E8D0, 0x1E8D6 },
    .{ 0x1E944, 0x1E94A },
    .{ 0xE0000, 0xE0FFF },
};

const ranges_contain := fn(ranges: Slice(*u32[2]), number: u32) -> b8 {
    let mut low: u64 = 0;
    let mut high := ranges.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        if number < ranges[middle][0] {
            high = middle;
        } else if number > ranges[middle][1] {
            low = middle + 1;
        } else {
            return true;
        }
    }
    return false;
};

/// The cells a character takes: 2 for a wide one, 0 for a mark that joins the one before it, else 1.
pub const character_width := fn(character: char) -> u64 {
    let number := character.value();
    if number < 0x300 {
        return 1;
    }
    if ranges_contain(ZERO_WIDTH, number) {
        return 0;
    }
    return if ranges_contain(WIDE, number) { 2 } else { 1 };
};

pub const text_width := fn(value: String) -> u64 {
    let mut width: u64 = 0;
    for character in value {
        width += character_width(character);
    }
    return width;
};

// The screen.

pub const Attributes := struct {
    is_bold: b8 = false;
    is_dim: b8 = false;
    is_underlined: b8 = false;
    /// Ink and paper swapped by the terminal, which stands out also without colour.
    is_reversed: b8 = false;
};

pub const INK_DEFAULT: Color = .{ red = 0xC0, green = 0xC0, blue = 0xC0 };

/// One character. Every cell is compared with the last frame's, so it stays small.
@c_layout
pub const Cell := struct {
    character: char = ' ';
    ink: Color = INK_DEFAULT;
    paper: Color = .{};
    attributes: Attributes = .{};
    /// The right half of the wide character in the cell before, which draws it.
    is_tail: b8 = false;
};

/// What the terminal can do, found when it is opened.
pub const Capabilities := struct {
    color_depth: ColorDepth;
    /// By the graphics protocol of kitty, which Ghostty and WezTerm speak too.
    has_images: b8;
    /// It was asked for and the terminal reports it.
    has_mouse: b8;
    /// False for a detached grid.
    is_terminal: b8;
};

pub const Options := struct {
    /// Draws on the terminal's second screen, so what stood on the first comes back at the end.
    is_alternate_screen: b8 = false;
    has_mouse: b8 = false;
    /// Hidden, or it blinks wherever the last cell was drawn.
    is_cursor_visible: b8 = false;
    /// Only the grid, with nothing read and no terminal needed, as for a test or a file.
    is_detached: b8 = false;
    memory: *mut arena.Arena = context.allocator;
};

pub const OpenError := union {
    /// Standard input or output is no terminal.
    not_terminal;
    /// This program already has one open.
    already_open;
    out_of_memory;
    failed: Failure;
};

const NUMBER_CELLS: u64 = 0;
const NUMBER_UNDECODED: u64 = 1;
const NUMBER_FRAMES: u64 = 2;
const NUMBER_WRITTEN: u64 = 3;
const NUMBER_EVENTS: u64 = 4;
const NUMBER_DROPPED: u64 = 5;
const NUMBER_HELD: u64 = 6;
const NUMBER_IMAGES: u64 = 7;

const TERMINAL: live.Kind = .{
    name = "terminal",
    numbers = .{
        .{ name = "cells" },
        .{ name = "undecoded input", unit = .bytes },
        .{ name = "frames" },
        .{ name = "written", unit = .bytes },
        .{ name = "events" },
        .{ name = "dropped input", unit = .bytes },
        .{ name = "held output", unit = .bytes },
        .{ name = "images" },
    },
};

pub const Statistics := struct {
    /// Frames presented, those that changed nothing included.
    frames: u64 = 0;
    written_bytes: u64 = 0;
    /// What the last frame cost.
    frame_written_bytes: u64 = 0;
    events: u64 = 0;
    /// Input that was too long to hold or belonged to nothing known.
    dropped_input_bytes: u64 = 0;
    /// What others printed since the opening and still waits.
    held_bytes: u64 = 0;
    dropped_held_bytes: u64 = 0;
};

const State := struct {
    options: Options;
    capabilities: Capabilities;
    size: Size = .{ columns = 80, rows = 24 };
    is_size_warned: b8 = false;
    /// The tables it was opened on, since a thread that crashes may have others in its context.
    input: *mut Input;
    output: *mut Output;
    /// Before raw mode, `.none` for a detached grid. It stays after a restore.
    saved: ?Saved = .none;
    /// The terminal is as it was before the opening, and frames go nowhere.
    is_restored: atomic.Atomic(b8) = .{};
    object: live.Object;
    statistics: Statistics = .{};
    /// The signals that would end or stop the program with the terminal still taken. `.none` for a detached grid.
    signals: ?signal.Watch = .none;
    /// One that was read and is still to be answered.
    signal_left: ?signal.Signal = .none;
    /// The program stood still, so whoever draws has to draw everything.
    was_suspended: b8 = false;

    /// What the program draws and what the terminal shows.
    back: Slice(*mut Cell);
    front: Slice(*mut Cell);
    /// False until a frame has written every cell.
    is_front_valid: b8 = false;

    write: u8[WRITE_BYTES_MAX] = .{};
    write_count: u64 = 0;
    /// Bytes got lost since the last frame, so the screen does not show what `front` says.
    is_write_lost: b8 = false;

    /// Kept between polls, as the text of a paste points into it.
    received: u8[RECEIVED_BYTES_MAX] = .{};
    received_count: u64 = 0;
    received_consumed: u64 = 0;
    /// A paste went out in part, so its begin marker goes back before the rest.
    is_paste_continued: b8 = false;
    /// An answer too long to hold was dropped, and what follows up to its end is too.
    is_answer_dropped: b8 = false;

    /// Of the images on the screen.
    image_first: u32 = 1;
    image_next: u32 = 1;
    /// The id of the image each slot of `image_draw` has drawn, 0 for none.
    image_slots: u32[IMAGE_SLOTS_MAX] = .{};

    /// `Output.held_streams` for as long as the screen holds back what is printed.
    held_streams: u32 = 0;

    /// The nearest palette index of the colours drawn lately, so that a pen that changes between a few colours searches
    /// for each once.
    color_memo: ColorMemo[COLOR_MEMO_COUNT] = .{};

    /// What others printed: for each time its stream in one byte, its length in three, and its bytes.
    held: Slice(*mut u8);
    /// How much of `held` is whole, `HELD_GIVEN` once it was given out.
    held_count: atomic.Atomic(u64) = .{};
};

const HELD_GIVEN: u64 = 0xFFFFFFFFFFFFFFFF;
const HELD_HEAD_BYTES: u64 = 4;

/// The open screen. One thread has it, and a program has one.
@opaque
pub const Terminal := struct {
    /// `.none` once it is closed.
    state: ?*mut State;
};

const Terminal.open_state := fn(screen: *Terminal) -> *mut State {
    let .some(state) := screen.state else {
        meta.trap(.memory, "a terminal was used after its close");
    };
    return state;
};

/// Opens the grid at the size of the terminal, or 80 by 24 where it does not say, and leaves the terminal
/// as it was when it fails.
pub const Terminal.open := fn(
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Terminal, OpenError) {
    if context.output.screen is .some(_) {
        return .error(.already_open);
    }
    let is_terminal := not options.is_detached and context.input.is_terminal() and context.output.is_terminal(.output);
    if not is_terminal and not options.is_detached {
        return .error(.not_terminal);
    }
    assert meta.size_of(Cell) == 16;
    let memory := options.memory;
    let room := memory.push_uninitialized(State, 1, site)!;
    let state := &mut room[0];
    let back := memory.push_slice(Cell, CELLS_MAX, site)!;
    let front := memory.push_slice(Cell, CELLS_MAX, site)!;
    let held := memory.push_uninitialized(u8, if options.is_detached { 0 } else { HELD_BYTES_MAX }, site)!;
    *state = .{
        options,
        capabilities = probe(options, is_terminal),
        input = context.input,
        output = context.output,
        held_streams = if options.is_detached { 0 } else { held_streams_of(context.output) },
        object = context.live.open(&TERMINAL, "terminal", site),
        back,
        front,
        held,
    };
    context.live.capacity_set(state.object, NUMBER_CELLS, CELLS_MAX);
    context.live.capacity_set(state.object, NUMBER_UNDECODED, PASTE_BYTES_MAX);
    context.live.capacity_set(state.object, NUMBER_HELD, state.held.count);
    let _ := state.size_refresh();
    context.live.set(state.object, NUMBER_CELLS, state.size.columns * state.size.rows);

    // Last of what can fail, so a failure leaves the terminal as it was, and with the screen known right after it, so
    // that a crash from here on finds what to put back.
    if not options.is_detached {
        switch context.input.raw_begin() {
            case .value(before): { state.saved = .some(before); };
            case .error(failure): {
                log.error("the terminal takes no raw mode", .{ code = failure.code }, site);
                context.live.close(state.object);
                return .error(.failed(failure));
            };
        }
        let output := context.output;
        output.locked(fn[output, state]() { output.screen = .some(state); });
        // Refused, which is logged there, the screen still works, and only such a signal leaves the terminal taken.
        if let .value(watch) := signal.Watch.create_behind(.{ suspend = true, resume = true }, site) {
            state.signals = .some(watch);
        }
    }
    state.enter();

    let screen: Terminal = .{ state = .some(state) };
    screen.clear();
    report(state, site);
    return screen;
};

/// Everything as it was, and then what others printed meanwhile. A second close does nothing.
#resource.Release
pub const Terminal.close := fn(screen: *mut Terminal) {
    let .some(state) := screen.state else {
        return;
    };
    screen.state = .none;
    state_close(state);
};

/// Takes the terminal, which is in raw mode, for the grid: at the opening, and again after a restore.
const State.enter := fn(state: *mut State) {
    state.write_count = 0;
    state.is_front_valid = false;
    state.image_first = state.image_next;
    state.image_slots = .{};
    state.held_count.store(0, .release);
    state.is_restored.store(false, .release);
    // Before the first escape, so nothing another thread prints can land on the screen.
    if state.saved is .some(_) {
        state.output.held_streams.store(state.held_streams, .release);
        state.output.is_held.store(true, .release);
    }
    state.push(if state.options.is_alternate_screen { "\x1B[?1049h" } else { "" });
    state.push(if state.options.is_cursor_visible { "" } else { "\x1B[?25l" });
    // Buttons, motion while one is held, and the one form of report whose columns go past 223.
    state.push(if state.capabilities.has_mouse { "\x1B[?1000h\x1B[?1002h\x1B[?1006h" } else { "" });
    // Marks around a paste, so that a newline in it is no enter.
    state.push("\x1B[?2004h\x1B[2J");
    state.flush();
};

/// Gives the terminal back, stops the program as Ctrl and Z does in a shell, and takes the terminal again once the
/// shell lets it go on. A program calls it for the key, which raw mode gives it in place of the signal. The next poll
/// gives a `.resized`, and everything has to be drawn again.
pub const Terminal.suspend := fn(screen: *Terminal) {
    let state := screen.open_state();
    if state.options.is_detached {
        return;
    }
    state.restore();
    if let .error(failure) := signal.suspend() {
        log.warn("the program cannot be stopped", .{ code = failure.code });
    }
    // What continued the program here is answered by what follows.
    if state.signal_left is .none and let .some(watch) := &mut state.signals {
        let arrived := watch.next(.some(.{}));
        state.signal_left = if arrived == .some(.resume) { .none } else { arrived };
    }
    state.take_again();
};

/// The terminal's settings from before the opening stay the ones to put back: what it has now may be a shell's, or this
/// program's own.
const State.take_again := fn(state: *mut State) {
    // Where the program was stopped without a word, this gives out what was held, and all is taken anew.
    state.restore();
    if let .error(failure) := state.input.raw_begin() {
        log.error("the terminal takes no raw mode", .{ code = failure.code });
    }
    state.enter();
    state.was_suspended = true;
};

/// Signals answered in one poll, so that a program that sends them in a loop cannot keep this one here.
const SIGNALS_MAX: u64 = 8;

/// What the system would do with a signal, with the terminal given back first. A signal the program watches itself does
/// not come here.
const Terminal.signals_answer := fn(screen: *Terminal) {
    let state := screen.open_state();
    let .some(watch) := &mut state.signals else {
        return;
    };
    for _ in 0 .. SIGNALS_MAX {
        let left := state.signal_left;
        state.signal_left = .none;
        let .some(arrived) := (if left is .some(_) { left } else { watch.next(.some(.{})) }) else {
            return;
        };
        switch arrived {
            case .suspend: { screen.suspend(); };
            // Somebody else stopped the program, and the shell has used the terminal since.
            case .resume: { state.take_again(); };
            case .interrupt, .terminate, .hangup: {
                state.restore();
                watch.close();
                state.signals = .none;
                if let .error(failure) := signal.raise(arrived) {
                    log.error("the program does not end by a signal", .{ signal = arrived, code = failure.code });
                }
                return;
            };
        }
    }
};

/// Puts the terminal back as it was before the screen this program has open, if any, and prints what was held. It takes
/// no lock, asks for no memory and logs nothing, so a signal handler and every way out of the program may call it, on
/// any thread and more than once. The `Terminal` stays to be closed.
pub const restore := fn() {
    let mut table: ?*mut Output = .some(context.output);
    while let .some(output) := table limit iterations TABLES_MAX {
        if let .some(state) := output.screen {
            state.restore();
            return;
        }
        table = output.inner;
    }
};

/// How many tables one may wrap another.
const TABLES_MAX: u64 = 8;

/// Ends what a frame cut in two may have left open: a sequence that takes a text, and the hold on the display of mode
/// 2026. Then no mouse, no marks around a paste, which the shell after this program would get, plain letters and a
/// cursor.
const RESTORE := "\x1B\\\x1B[?2026l\x1B[?1006l\x1B[?1002l\x1B[?1000l\x1B[?2004l\x1B[0m\x1B[?25h";
const RESTORE_SCREEN := "\x1B[?1049l";
/// Below what was drawn, wherever in it the cursor was.
const RESTORE_LINE := "\x1B[9999;1H\n";

const State.restore := fn(state: *mut State) {
    if state.is_restored.exchange(true, .acquire_release) {
        return;
    }
    // Past `state.write`, which another thread may be filling. What fails has nobody to tell.
    _ = write_all(state.output, .output, RESTORE.bytes());
    state.images_restore();
    let last := if state.options.is_alternate_screen { RESTORE_SCREEN } else { RESTORE_LINE };
    _ = write_all(state.output, .output, last.bytes());
    if let .some(saved) := &state.saved {
        state.input.raw_end(saved);
        state.output.is_held.store(false, .release);
        state.held_print(state.held_count.exchange(HELD_GIVEN, .acquire_release));
    }
};

/// Takes the images off in a few writes, the commands of a batch of images together, since a program that drew a
/// changing picture may have thousands and the terminal is being given back.
const State.images_restore := fn(state: *mut State) {
    let mut batch: u8[IMAGE_REMOVE_BATCH_BYTES] = .{};
    let mut batch_count: u64 = 0;
    for id in state.image_first .. state.image_next {
        let mut room: u8[IMAGE_REMOVE_BYTES_MAX] = .{};
        storage.copy(batch[batch_count .. batch_count + IMAGE_REMOVE_BYTES_MAX], image_remove_text(id, &mut room));
        batch_count += IMAGE_REMOVE_BYTES_MAX;
        if batch_count == IMAGE_REMOVE_BATCH_BYTES {
            _ = write_all(state.output, .output, batch[..batch_count]);
            batch_count = 0;
        }
    }
    if batch_count > 0 {
        _ = write_all(state.output, .output, batch[..batch_count]);
    }
};

/// Each part to the stream it was printed to.
const State.held_print := fn(state: *State, count: u64) {
    let mut at: u64 = 0;
    while at + HELD_HEAD_BYTES <= count limit iterations HELD_BYTES_MAX {
        let head := state.held[at .. at + HELD_HEAD_BYTES];
        let part_count := u64.(head[1]) | (u64.(head[2]) << 8) | (u64.(head[3]) << 16);
        at += HELD_HEAD_BYTES;
        let stream: Stream = if head[0] == 0 { .output } else { .error_output };
        _ = write_all(state.output, stream, state.held[at .. at + part_count]);
        at += part_count;
    }
};

const state_close := fn(state: *mut State) {
    state.flush();
    state.restore();
    if let .some(watch) := &mut state.signals {
        watch.close();
        state.signals = .none;
    }
    if state.saved is .some(_) {
        let output := state.output;
        output.locked(fn[output]() { output.screen = .none; });
    }
    context.live.close(state.object);
    let statistics := state.statistics;
    if statistics.dropped_held_bytes > 0 {
        log.warn("more was printed under the screen than is held", .{ dropped = statistics.dropped_held_bytes });
    }
    log.info(
        "terminal closed",
        .{ frames = statistics.frames, written = statistics.written_bytes, events = statistics.events },
    );
};

/// Keeps what someone prints under the screen, and says false once a restore gave out what was kept. The lock is held.
const State.hold := fn(state: *mut State, stream: Stream, bytes: Slice(*u8)) -> b8 {
    let begin := state.held_count.load(.acquire);
    if begin == HELD_GIVEN {
        return false;
    }
    let statistics := &mut state.statistics;
    let room := math.subtract_saturate(state.held.count - begin, HELD_HEAD_BYTES);
    let count := math.min(bytes.count, room);
    if count > 0 {
        let first := begin + HELD_HEAD_BYTES;
        state.held[begin] = if stream == .output { 0 } else { 1 };
        for index in 0 .. HELD_HEAD_BYTES - 1 {
            state.held[begin + 1 + index] = convert.truncate(u8, count >> (8 * index));
        }
        storage.copy(state.held[first .. first + count], bytes[..count]);
        // A restore between the two gave out what stood before, and this goes past the screen.
        if state.held_count.compare_exchange(begin, first + count, .acquire_release) is .error(_) {
            return false;
        }
    }
    statistics.held_bytes += count;
    statistics.dropped_held_bytes += bytes.count - count;
    context.live.set(state.object, NUMBER_HELD, statistics.held_bytes);
    return true;
};

pub const Terminal.capabilities := fn(screen: *Terminal) -> Capabilities {
    return screen.open_state().capabilities;
};

pub const Terminal.statistics := fn(screen: *Terminal) -> Statistics {
    return screen.open_state().statistics;
};

/// From the environment alone. A terminal can be asked for more, but one that does not know the question never answers.
const probe := fn(options: Options, is_terminal: b8) -> Capabilities {
    let name := variable("TERM");
    let program := variable("TERM_PROGRAM");
    let depth_name := variable("COLORTERM");
    let is_dumb := name == "" or name == "dumb";
    // "-direct" is terminfo's own word for 24 bits.
    let is_full := text.contains(depth_name, "truecolor")
        or text.contains(depth_name, "24bit")
        or text.contains(name, "-direct");
    let color_depth: ColorDepth = if not is_terminal or is_dumb or variable("NO_COLOR").count > 0 {
        .none
    } else if is_full {
        .full
    } else if text.contains(name, "256color") {
        .palette
    } else {
        .sixteen
    };
    // By name, as every such program does. A wrong guess costs a picture, not a screen of letters.
    let is_kitty := variable("KITTY_WINDOW_ID").count > 0
        or text.contains(name, "kitty")
        or program == "ghostty"
        or program == "WezTerm";
    return .{
        color_depth,
        has_images = is_terminal and is_kitty,
        has_mouse = options.has_mouse and is_terminal and not is_dumb,
        is_terminal,
    };
};

/// Says what is missing, so that a pale interface is explained.
const report := fn(state: *State, site: meta.Location) {
    let capabilities := state.capabilities;
    let depth := capabilities.color_depth.text();
    log.info(
        "terminal opened",
        .{ term = variable("TERM"), color = depth, columns = state.size.columns, rows = state.size.rows },
        site,
    );
    if not capabilities.is_terminal {
        return;
    }
    if capabilities.color_depth != .full {
        log.warn("the terminal shows fewer colours, COLORTERM=truecolor says it can show all", .{ color = depth });
    }
    if not capabilities.has_images {
        log.warn("the terminal shows no images, as kitty, Ghostty and WezTerm do");
    }
    if state.options.has_mouse and not capabilities.has_mouse {
        log.warn("the terminal reports no mouse");
    }
};

/// Whether the size changed. A terminal that does not say keeps the one it had.
const State.size_refresh := fn(state: *mut State) -> b8 {
    let .some(found) := context.output.size() else {
        return false;
    };
    let is_larger := found.columns > COLUMNS_MAX or found.rows > ROWS_MAX;
    // Once, since a window drawn larger would else log at every step.
    if is_larger and not state.is_size_warned {
        state.is_size_warned = true;
        log.warn("the terminal is larger than the grid", .{ columns = found.columns, rows = found.rows });
    }
    let size: Size = .{ columns = math.min(found.columns, COLUMNS_MAX), rows = math.min(found.rows, ROWS_MAX) };
    if size == state.size {
        return false;
    }
    state.size = size;
    context.live.set(state.object, NUMBER_CELLS, size.columns * size.rows);
    return true;
};

// Output.

/// All of `state.write`, but no more of it once the terminal was put back.
const frame_write := fn(state: *mut State) -> Result(void, Failure) {
    let mut written: u64 = 0;
    while written < state.write_count and not state.is_restored.load(.acquire) limit iterations WRITE_BYTES_MAX {
        written += state.output.write(.output, state.write[written .. state.write_count])!;
    }
};

const State.flush := fn(state: *mut State) {
    if state.write_count == 0 {
        return;
    }
    if state.is_restored.load(.acquire) {
        state.write_count = 0;
        return;
    }
    // A detached grid writes to whatever standard output is.
    if let .error(failure) := frame_write(state) {
        // It is not tried again: the next frame repaints everything.
        state.is_write_lost = true;
        log.error("writing to the terminal failed", .{ bytes = state.write_count, code = failure.code });
        context.live.failed(state.object, "writing failed");
    }
    state.statistics.written_bytes += state.write_count;
    context.live.add(state.object, NUMBER_WRITTEN, state.write_count);
    log.count("terminal.written_bytes", state.write_count);
    state.write_count = 0;
};

const State.push := fn(state: *mut State, part: String) {
    state.push_bytes(part.bytes());
};

/// The bytes are valid UTF-8 whole, since the caller made them so.
const State.push_bytes := fn(state: *mut State, bytes: Slice(*u8)) {
    let mut rest := bytes;
    while rest.count > 0 limit iterations bytes.count {
        if state.write_count == WRITE_BYTES_MAX {
            state.flush();
        }
        let count := math.min(rest.count, WRITE_BYTES_MAX - state.write_count);
        storage.copy(state.write[state.write_count .. state.write_count + count], rest[..count]);
        state.write_count += count;
        rest = rest[count..];
    }
};

const State.push := fn(state: *mut State, character: char) {
    let encoded := text.encode(character);
    state.push_bytes(encoded.bytes[..encoded.count]);
};

/// By hand, since it runs for every cell.
const State.push := fn(state: *mut State, number: u64) {
    let mut digits: u8[20] = .{};
    let mut first := digits.count;
    let mut rest := number;
    loop limit iterations 20 {
        first -= 1;
        digits[first] = '0' + convert.exact(u8, rest % 10);
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    state.push_bytes(digits[first..]);
};

const State.push_move := fn(state: *mut State, column: u64, row: u64) {
    state.push("\x1B[");
    state.push(row + 1);
    state.push(";");
    state.push(column + 1);
    state.push("H");
};

const digit_count := fn(number: u64) -> u64 {
    let mut count: u64 = 1;
    let mut rest := number / 10;
    while rest > 0 limit iterations 20 {
        count += 1;
        rest /= 10;
    }
    return count;
};

const COLOR_MEMO_COUNT: u64 = 64;

/// A colour that was asked for, with its index, `key` holding the three bytes and a bit above them to tell it from empty.
const ColorMemo := struct {
    key: u32 = 0;
    index: u32 = 0;
};

const COLOR_MEMO_KEY_SET: u32 = 1 << 24;

/// The nearest of the sixteen, or of the 256, as the terminal has colours, found once for the colours it is asked about.
const State.color_index := fn(state: *mut State, wanted: Color) -> u32 {
    let key: u32 = (u32.(wanted.red) << 16) | (u32.(wanted.green) << 8) | u32.(wanted.blue) | COLOR_MEMO_KEY_SET;
    let place := (u64.(wanted.red) * 3 + u64.(wanted.green) * 5 + u64.(wanted.blue) * 7) % COLOR_MEMO_COUNT;
    let kept := &mut state.color_memo[place];
    if kept.key == key {
        return kept.index;
    }
    let index := if state.capabilities.color_depth == .sixteen { sixteen_index(wanted) } else { palette_index(wanted) };
    *kept = .{ key, index };
    return index;
};

const State.push_color := fn(state: *mut State, wanted: Color, is_ink: b8) {
    switch state.capabilities.color_depth {
        case .none: {};
        case .sixteen: {
            let index := state.color_index(wanted);
            // 30 and 40 on for the dim eight, 90 and 100 on for the bright.
            let first: u32 = if index < 8 { 30 } else { 82 };
            state.push("\x1B[");
            state.push(first + index + (if is_ink { 0 } else { 10 }));
            state.push("m");
        };
        case .palette: {
            state.push(if is_ink { "\x1B[38;5;" } else { "\x1B[48;5;" });
            state.push(state.color_index(wanted));
            state.push("m");
        };
        case .full: {
            state.push(if is_ink { "\x1B[38;2;" } else { "\x1B[48;2;" });
            state.push(wanted.red);
            state.push(";");
            state.push(wanted.green);
            state.push(";");
            state.push(wanted.blue);
            state.push("m");
        };
    }
};

// The grid.

pub const Terminal.size := fn(screen: *Terminal) -> Size {
    return screen.open_state().size;
};

/// Blanks on `paper`, which a frame starts from.
pub const Terminal.clear := fn(screen: *Terminal, paper: Color = .{}) {
    let state := screen.open_state();
    storage.fill(state.back[..state.size.columns * state.size.rows], .{ paper });
};

/// Outside the grid it does nothing, so a caller need not clip.
pub const Terminal.cell_set := fn(screen: *Terminal, column: u64, row: u64, cell: Cell) {
    let state := screen.open_state();
    if column < state.size.columns and row < state.size.rows {
        state.back[row * state.size.columns + column] = cell;
    }
};

pub const Terminal.cell := fn(screen: *Terminal, column: u64, row: u64) -> ?Cell {
    let state := screen.open_state();
    if column >= state.size.columns or row >= state.size.rows {
        return .none;
    }
    return .some(state.back[row * state.size.columns + column]);
};

/// Has the next frame write every cell, as after another program drew on the screen.
pub const Terminal.invalidate := fn(screen: *Terminal) {
    screen.open_state().is_front_valid = false;
};

/// Sends every cell that differs from what the terminal shows, and nothing when none does.
pub const Terminal.present := fn(screen: *Terminal) {
    let state := screen.open_state();
    @trace("terminal.present") {
        let before := state.statistics.written_bytes;
        frame_encode(state);
        state.flush();
        let count := state.size.columns * state.size.rows;
        storage.copy(state.front[..count], state.back[..count]);
        state.is_front_valid = not state.is_write_lost;
        state.is_write_lost = false;
        state.statistics.frames += 1;
        state.statistics.frame_written_bytes = state.statistics.written_bytes - before;
        context.live.add(state.object, NUMBER_FRAMES);
    }
};

/// What the terminal draws the next character in, and where. `.none` for what is not known.
const Pen := struct {
    attributes: ?Attributes = .none;
    ink: ?Color = .none;
    paper: ?Color = .none;
    column: ?u64 = .none;
    row: u64 = 0;
};

const is_control := fn(character: char) -> b8 {
    let number := character.value();
    return number < 0x20 or (number >= 0x7F and number < 0xA0);
};

/// The bytes it takes to write the unchanged cells of `row` from `from` to `to` again with `pen`, `.none` when one of
/// them would look different or move the cursor by other than a cell.
const gap_bytes := fn(state: *State, pen: *Pen, row: u64, from: u64, to: u64) -> ?u64 {
    let mut count: u64 = 0;
    for column in from .. to {
        let cell := &state.back[row * state.size.columns + column];
        let is_same_style := pen.attributes == .some(cell.attributes)
            and pen.ink == .some(cell.ink)
            and pen.paper == .some(cell.paper);
        if not is_same_style or cell.is_tail or is_control(cell.character) {
            return .none;
        }
        if cell.character.value() >= EMOJI_FIRST or character_width(cell.character) != 1 {
            return .none;
        }
        count += text.encode(cell.character).count;
    }
    return .some(count);
};

const State.push_style := fn(state: *mut State, pen: *mut Pen, cell: *Cell) {
    if pen.attributes != .some(cell.attributes) {
        // Everything off first, as no sequence takes the underline away and leaves the colours.
        state.push("\x1B[0m");
        state.push(if cell.attributes.is_bold { "\x1B[1m" } else { "" });
        state.push(if cell.attributes.is_dim { "\x1B[2m" } else { "" });
        state.push(if cell.attributes.is_underlined { "\x1B[4m" } else { "" });
        state.push(if cell.attributes.is_reversed { "\x1B[7m" } else { "" });
        pen.attributes = .some(cell.attributes);
        pen.ink = .none;
        pen.paper = .none;
    }
    if pen.ink != .some(cell.ink) {
        state.push_color(cell.ink, true);
        pen.ink = .some(cell.ink);
    }
    if pen.paper != .some(cell.paper) {
        state.push_color(cell.paper, false);
        pen.paper = .some(cell.paper);
    }
};

/// The changed cells, one style for as long as it holds and a move only where the row breaks, which is a quarter of the
/// bytes of a move, a colour and a character for each. A repaint writes over what stands there and clears nothing, as a
/// cleared screen would flicker at every step of a resize.
const frame_encode := fn(state: *mut State) {
    let columns := state.size.columns;
    let mut pen: Pen = .{};
    let mut is_started := false;
    for row in 0 .. state.size.rows {
        for column in 0 .. columns {
            let index := row * columns + column;
            let cell := state.back[index];
            if state.is_front_valid and cell == state.front[index] {
                continue;
            }
            if not is_started {
                // Mode 2026: the terminal shows the frame when it is whole. One that does not know it ignores it.
                state.push("\x1B[?2026h");
                is_started = true;
            }
            // The wide character before a tail draws it, and a tail without one is a blank.
            let has_head := column > 0
                and not state.back[index - 1].is_tail
                and character_width(state.back[index - 1].character) == 2;
            if cell.is_tail and has_head {
                continue;
            }

            if
                let .some(from) := pen.column
                and pen.row == row
                and from < column
                and column - from <= GAP_CELLS_MAX
                and let .some(count) := gap_bytes(state, &pen, row, from, column)
                and count <= 4 + digit_count(row + 1) + digit_count(column + 1)
                {
                    for gap in from .. column {
                        state.push(state.back[row * columns + gap].character);
                    }
                    pen.column = .some(column);
                }
            if pen.row != row or pen.column != .some(column) {
                state.push_move(column, row);
                pen.row = row;
            }
            state.push_style(&mut pen, &cell);

            // A control character would be a command to the terminal, and pasted text can hold one. The terminal moves
            // on by what it drew, so anything that does not take exactly the cells it has here is a blank.
            let width := character_width(cell.character);
            let has_tail := column + 1 < columns and state.back[index + 1].is_tail;
            let is_blank := cell.is_tail
                or is_control(cell.character)
                or width == 0
                or (width == 2 and not has_tail);
            state.push(if is_blank { ' ' } else { cell.character });
            let is_place_known := is_blank or (width == 1 and cell.character.value() < EMOJI_FIRST);
            pen.column = if is_place_known { .some(column + 1) } else { .none };
        }
    }
    if is_started {
        // So that whatever else writes to the terminal does not go on in the last cell's style.
        state.push("\x1B[0m\x1B[?2026l");
    }
};

// Input.

pub const Key := union {
    /// What the key types. With Ctrl it is the letter, lower case.
    character: char;
    escape;
    enter;
    tab;
    backspace;
    delete;
    insert;
    up;
    down;
    left;
    right;
    home;
    end;
    page_up;
    page_down;
    /// F1 to F12.
    function: u8;
};

/// "escape", "f10" or the character, for a line of a log or of a help page. In `context.temporary`.
pub const Key.text := fn(key: Key) -> String {
    return switch key {
        case .character(character): { if character == ' ' { "space" } else { f"{character}" } };
        case .escape: { "escape" };
        case .enter: { "enter" };
        case .tab: { "tab" };
        case .backspace: { "backspace" };
        case .delete: { "delete" };
        case .insert: { "insert" };
        case .up: { "up" };
        case .down: { "down" };
        case .left: { "left" };
        case .right: { "right" };
        case .home: { "home" };
        case .end: { "end" };
        case .page_up: { "page up" };
        case .page_down: { "page down" };
        case .function(number): { f"f{number}" };
    };
};

pub const Modifiers := struct {
    has_shift: b8 = false;
    has_alt: b8 = false;
    has_control: b8 = false;
};

pub const KeyPress := struct {
    key: Key;
    modifiers: Modifiers = .{};
};

pub const MouseButton := enum u8 {
    left;
    middle;
    right;
};

/// Where the mouse is, in cells from 0.
pub const Pointer := struct {
    column: u64;
    row: u64;
    modifiers: Modifiers;
};

pub const Event := union {
    key: KeyPress;
    mouse_pressed: struct { button: MouseButton; pointer: Pointer; };
    mouse_released: struct { button: MouseButton; pointer: Pointer; };
    /// With a button held.
    mouse_moved: Pointer;
    wheel_up: Pointer;
    wheel_down: Pointer;
    /// Of a wheel that tilts, or two fingers that move sideways.
    wheel_left: Pointer;
    wheel_right: Pointer;
    /// Also after the program stood still, which leaves nothing of what was drawn.
    resized: Size;
    /// As the terminal sent it, control characters included. It stands until the next poll.
    pasted: Slice(*u8);
    /// The answer to `clipboard_request`, in base64 as it came. It stands until the next poll.
    clipboard: Slice(*u8);
};

const Step := union {
    /// The sequence has not all arrived.
    incomplete;
    /// This many bytes mean nothing to this module.
    skipped: u64;
    /// The event and the bytes it took.
    found: (Event, u64);
};

const key_step := fn(key: Key, modifiers: Modifiers, count: u64) -> Step {
    return .found((.key(.{ key, modifiers }), count));
};

/// The modifiers of an xterm sequence, one more than a mask. 0 and 1 are both none.
const modifiers_of := fn(parameter: u32) -> Modifiers {
    let mask := math.subtract_saturate(parameter, 1);
    return .{ has_shift = (mask & 1) != 0, has_alt = (mask & 2) != 0, has_control = (mask & 4) != 0 };
};

/// `ESC [ number ~`. The numbers left out are gaps, and from 25 on function keys with shift that nobody binds.
const key_of_number := fn(number: u32) -> ?Key {
    return switch number {
        case 1, 7: { .some(.home) };
        case 2: { .some(.insert) };
        case 3: { .some(.delete) };
        case 4, 8: { .some(.end) };
        case 5: { .some(.page_up) };
        case 6: { .some(.page_down) };
        case 11 ..= 15: { .some(.function(convert.exact(u8, number - 10))) };
        case 17 ..= 21: { .some(.function(convert.exact(u8, number - 11))) };
        case 23, 24: { .some(.function(convert.exact(u8, number - 12))) };
        case _: { .none };
    };
};

/// The last byte of `ESC [ … letter` and of `ESC O letter`.
const key_of_letter := fn(letter: u8) -> ?Key {
    return switch letter {
        case 'A': { .some(.up) };
        case 'B': { .some(.down) };
        case 'C': { .some(.right) };
        case 'D': { .some(.left) };
        case 'H': { .some(.home) };
        case 'F': { .some(.end) };
        case 'P' ..= 'S': { .some(.function(letter - 'P' + 1)) };
        case _: { .none };
    };
};

/// The report `ESC [ < code ; column ; row M`, or `m` for a button that came up. `count` is its length.
const mouse_step := fn(parameters: u32[PARAMETERS_MAX], parameter_count: u64, last: u8, count: u64) -> Step {
    if parameter_count < 3 {
        return .skipped(count);
    }
    let code := parameters[0];
    let pointer: Pointer = .{
        column = math.subtract_saturate(parameters[1], 1),
        row = math.subtract_saturate(parameters[2], 1),
        modifiers = .{ has_shift = (code & 4) != 0, has_alt = (code & 8) != 0, has_control = (code & 16) != 0 },
    };
    // The buttons past the wheel, "back" and "forward" among them.
    if (code & 128) != 0 {
        return .skipped(count);
    }
    if (code & 64) != 0 {
        let turned: Event = switch code & 3 {
            case 0: { .wheel_up(pointer) };
            case 1: { .wheel_down(pointer) };
            case 2: { .wheel_left(pointer) };
            case _: { .wheel_right(pointer) };
        };
        return .found((turned, count));
    }
    if (code & 32) != 0 {
        return .found((.mouse_moved(pointer), count));
    }
    let button: MouseButton = switch code & 3 {
        case 0: { .left };
        case 1: { .middle };
        case 2: { .right };
        // Some button came up, which only older reports say.
        case _: { return .skipped(count); };
    };
    let event: Event = if last == 'M' {
        .mouse_pressed(.{ button, pointer })
    } else {
        .mouse_released(.{ button, pointer })
    };
    return .found((event, count));
};

/// `bytes` from an `ESC [` on.
const control_step := fn(bytes: Slice(*u8)) -> Step {
    let mut position: u64 = 2;
    let mut is_mouse := false;
    if position < bytes.count and (bytes[position] == '<' or bytes[position] == '?' or bytes[position] == '>') {
        is_mouse = bytes[position] == '<';
        position += 1;
    }
    let mut parameters: u32[PARAMETERS_MAX] = .{};
    let mut parameter_count: u64 = 0;
    let mut digits: u64 = 0;
    let mut is_too_long := false;
    while position < bytes.count limit iterations bytes.count {
        let byte := bytes[position];
        if byte == ';' or byte == ':' {
            parameter_count = math.min(parameter_count + 1, PARAMETERS_MAX);
            digits = 0;
        } else if byte >= '0' and byte <= '9' {
            digits += 1;
            // A number of more digits is noise.
            is_too_long = is_too_long or digits > PARAMETER_DIGITS_MAX;
            if not is_too_long and parameter_count < PARAMETERS_MAX {
                parameters[parameter_count] = parameters[parameter_count] * 10 + (byte - '0');
            }
        } else {
            break;
        }
        position += 1;
    }
    if position >= bytes.count {
        // One this long never ends, and would be held against the terminal for good.
        return if bytes.count >= SEQUENCE_BYTES_MAX { .skipped(bytes.count) } else { .incomplete };
    }
    let last := bytes[position];
    let count := position + 1;
    parameter_count = math.min(parameter_count + 1, PARAMETERS_MAX);
    if last < 0x40 or last > 0x7E or is_too_long {
        return .skipped(count);
    }
    if is_mouse {
        return mouse_step(parameters, parameter_count, last, count);
    }
    // Shift and tab, the one pair with a sequence of its own.
    if last == 'Z' {
        return key_step(.tab, .{ has_shift = true }, count);
    }
    let found := if last == '~' { key_of_number(parameters[0]) } else { key_of_letter(last) };
    let .some(key) := found else {
        return .skipped(count);
    };
    return key_step(key, modifiers_of(parameters[1]), count);
};

/// A paste is incomplete until its end marker is there.
const paste_step := fn(bytes: Slice(*u8)) -> Step {
    let body := bytes[PASTE_BEGIN.count..];
    let .some(length) := text.find(body, PASTE_END.bytes()) else {
        return .incomplete;
    };
    let count := PASTE_BEGIN.count + length + PASTE_END.count;
    return if length == 0 { .skipped(count) } else { .found((.pasted(body[..length]), count)) };
};

/// Where the end of an answer starts, a bell or `ESC \`, and its length. An `ESC` at the very end may be half of one.
const answer_end_find := fn(bytes: Slice(*u8)) -> ?(u64, u64) {
    for index in 0 .. bytes.count {
        if bytes[index] == BELL {
            return .some((index, 1));
        }
        if bytes[index] == ESCAPE and index + 1 < bytes.count and bytes[index + 1] == '\\' {
            return .some((index, 2));
        }
    }
    return .none;
};

/// An answer of the terminal, `ESC ] number ; … bell`. Only the clipboard's says anything, `52;c;<base64>`; the others
/// are taken away, so that no answer is ever read as keys.
const answer_step := fn(bytes: Slice(*u8)) -> Step {
    let .some((length, end_count)) := answer_end_find(bytes[2..]) else {
        return .incomplete;
    };
    let count := 2 + length + end_count;
    let body := bytes[2 .. 2 + length];
    let .some(selection) := text.strip_prefix(body, CLIPBOARD_REPLY.bytes()) else {
        return .skipped(count);
    };
    // The selection is `c`, or another the terminal chose to answer from.
    let .some(separator) := text.find(selection, ";".bytes()) else {
        return .skipped(count);
    };
    let payload := selection[separator + 1..];
    // A `?` is the question itself, sent back by a terminal that does not answer.
    if payload.count == 0 or (payload.count == 1 and payload[0] == '?') {
        return .skipped(count);
    }
    return .found((.clipboard(payload), count));
};

/// The first event of `bytes`. `is_final` says that no more bytes come for now, which alone tells the escape key from
/// the start of a sequence.
const step := fn(bytes: Slice(*u8), is_final: b8) -> Step
requires bytes.count > 0
{
    let first := bytes[0];
    if first == ESCAPE {
        return escape_step(bytes, is_final);
    }
    switch first {
        case '\r', '\n': { return key_step(.enter, .{}, 1); };
        case '\t': { return key_step(.tab, .{}, 1); };
        case 0x08, 0x7F: { return key_step(.backspace, .{}, 1); };
        case _: {};
    }
    if first < 0x20 {
        // 0 is Ctrl and the space bar, 1 to 26 are Ctrl and a letter, and past the escape follow \ ] ^ and _.
        let character := if first == 0 {
            ' '
        } else {
            char.from(u32.(first) + (if first <= 26 { 0x60 } else { 0x40 })).or(' ')
        };
        return key_step(.character(character), .{ has_control = true }, 1);
    }
    return switch text.decode(bytes) {
        case .character(found): { key_step(.character(found.value), .{}, found.count) };
        case .malformed(count): { .skipped(count) };
        case .incomplete: { if is_final { .skipped(bytes.count) } else { .incomplete } };
    };
};

const escape_step := fn(bytes: Slice(*u8), is_final: b8) -> Step {
    if bytes.count == 1 {
        return if is_final { key_step(.escape, .{}, 1) } else { .incomplete };
    }
    if text.starts_with(bytes, PASTE_BEGIN.bytes()) {
        return paste_step(bytes);
    }
    let second := bytes[1];
    // What starts a sequence, with none behind it.
    if bytes.count == 2 and is_final and (second == '[' or second == 'O') {
        return key_step(.character(char.from(second).or(' ')), .{ has_alt = true }, 2);
    }
    if second == '[' {
        return control_step(bytes);
    }
    if second == ']' {
        if bytes.count == 2 and not is_final {
            return .incomplete;
        }
        // Every answer starts with a number, and without one this is Alt and the bracket.
        if bytes.count > 2 and bytes[2] >= '0' and bytes[2] <= '9' {
            return answer_step(bytes);
        }
    }
    if second == 'O' {
        if bytes.count < 3 {
            return .incomplete;
        }
        let .some(key) := key_of_letter(bytes[2]) else {
            return .skipped(3);
        };
        return key_step(key, .{}, 3);
    }
    if second == ESCAPE {
        if bytes.count > 2 {
            // The escape key and then whatever follows it. Taken as Alt with that sequence, it would swallow the key a
            // person pressed to leave a field.
            return key_step(.escape, .{}, 1);
        }
        return if is_final { key_step(.escape, .{ has_alt = true }, 2) } else { .incomplete };
    }
    // Alt: an escape before the key as it comes alone.
    return switch step(bytes[1..], is_final) {
        case .incomplete: { .incomplete };
        case .skipped(count): { .skipped(count + 1) };
        case .found((.key(press), count)): {
            let mut modifiers := press.modifiers;
            modifiers.has_alt = true;
            key_step(press.key, modifiers, count + 1)
        };
        case .found((event, count)): { .found((event, count + 1)) };
    };
};

pub const Decoded := struct {
    events: Slice(*mut Event);
    /// What was used. The rest is an unfinished sequence, or more than `events` had room for.
    count: u64;
    /// Of these, the bytes that meant nothing.
    skipped: u64;
};

/// The decoder of `poll` over bytes from anywhere. `is_final` says that no more come for now.
pub const decode := fn(bytes: Slice(*u8), is_final: b8, into: Slice(*mut Event)) -> Decoded {
    let mut position: u64 = 0;
    let mut event_count: u64 = 0;
    let mut skipped: u64 = 0;
    while position < bytes.count and event_count < into.count limit iterations bytes.count {
        switch step(bytes[position..], is_final) {
            case .incomplete: { break; };
            case .skipped(count): {
                position += count;
                skipped += count;
            };
            case .found((event, count)): {
                into[event_count] = event;
                event_count += 1;
                position += count;
            };
        }
    }
    return .{ events = into[..event_count], count = position, skipped };
};

/// All that happened since the last poll, as far as `into` has room. It never waits. Half a sequence or half a paste is
/// kept and joined with what the next poll reads.
pub const Terminal.poll := fn(screen: *Terminal, into: Slice(*mut Event)) -> Slice(*mut Event)
requires into.count > 0
{
    let state := screen.open_state();
    if state.options.is_detached {
        return into[..0];
    }
    screen.signals_answer();
    let mut count: u64 = 0;
    // First, so a program that stops at the first event still knows the size before it draws.
    if state.size_refresh() or state.was_suspended {
        state.was_suspended = false;
        log.debug("terminal resized", .{ columns = state.size.columns, rows = state.size.rows });
        screen.clear();
        screen.invalidate();
        into[0] = .resized(state.size);
        count = 1;
    }
    if count < into.count {
        let held := received_compact(state);
        let read := context.input.read_waiting(state.received[held .. held + READ_BYTES_MAX]);
        // A read that is not full is all there was, so an escape at its end is the key.
        count += received_decode(state, held + read, read < READ_BYTES_MAX, into[count..]);
    }
    state.statistics.events += count;
    context.live.add(state.object, NUMBER_EVENTS, count);
    return into[..count];
};

/// Moves what the last poll left to the front, and the marker before the rest of a paste it gave out in part.
const received_compact := fn(state: *mut State) -> u64 {
    let marker_count := if state.is_paste_continued { PASTE_BEGIN.count } else { 0 };
    let rest := state.received_count - state.received_consumed;
    assert rest + marker_count <= PASTE_BYTES_MAX;
    storage.move(state.received[..], state.received_consumed .. state.received_count, marker_count);
    storage.copy(state.received[..marker_count], PASTE_BEGIN.bytes()[..marker_count]);
    state.received_count = rest + marker_count;
    state.received_consumed = 0;
    state.is_paste_continued = false;
    return state.received_count;
};

/// How much of an unfinished paste can go out: whole characters, and nothing that may be the start of the end marker.
const paste_cut := fn(bytes: Slice(*u8)) -> u64 {
    let mut cut := bytes.count;
    for index in math.subtract_saturate(bytes.count, PASTE_END.count - 1) .. bytes.count {
        if bytes[index] == ESCAPE {
            cut = index;
            break;
        }
    }
    // Back to where the last character starts, and before it when it has not all arrived.
    for back in 1 ..= math.min(cut, 4) {
        if (bytes[cut - back] & 0xC0) != 0x80 {
            return if text.decode(bytes[cut - back .. cut]) is .incomplete { cut - back } else { cut };
        }
    }
    return cut;
};

/// How much of `bytes` is still the answer that was dropped: up to its end, or to the first byte that base64 does not
/// have, so that one which never ends does not eat what is typed after it.
const answer_rest := fn(state: *mut State, bytes: Slice(*u8)) -> u64 {
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        if text.is_letter_or_digit(byte) or byte == '+' or byte == '/' or byte == '=' {
            continue;
        }
        state.is_answer_dropped = false;
        if byte == ESCAPE and index + 1 < bytes.count and bytes[index + 1] == '\\' {
            return index + 2;
        }
        return if byte == BELL or byte == ESCAPE { index + 1 } else { index };
    }
    return bytes.count;
};

const State.drop := fn(state: *mut State, count: u64) {
    state.statistics.dropped_input_bytes += count;
    context.live.add(state.object, NUMBER_DROPPED, count);
};

const received_decode := fn(state: *mut State, size: u64, is_final: b8, into: Slice(*mut Event)) -> u64 {
    let bytes := state.received[..size];
    let start := if state.is_answer_dropped { answer_rest(state, bytes) } else { 0 };
    let decoded := decode(bytes[start..], is_final, into);
    state.drop(start + decoded.skipped);
    let mut count := decoded.events.count;
    let mut consumed := start + decoded.count;

    // Only a paste and an answer are unfinished for this long.
    if size - consumed > PASTE_BYTES_MAX and count < into.count {
        let rest := bytes[consumed..];
        if rest[1] == ']' {
            log.warn("the terminal's answer is too long and was dropped", .{ bytes = rest.count });
            state.drop(rest.count);
            state.is_answer_dropped = true;
            consumed = size;
        } else {
            let body := rest[PASTE_BEGIN.count..];
            let cut := paste_cut(body);
            into[count] = .pasted(body[..cut]);
            count += 1;
            consumed += PASTE_BEGIN.count + cut;
            state.is_paste_continued = true;
        }
    }
    if size - consumed > PASTE_BYTES_MAX {
        // More events than the caller had room for, and more behind them than is held.
        log.error("the terminal sent more than was read", .{ dropped = size - consumed });
        state.drop(size - consumed);
        consumed = size;
    }
    state.received_count = size;
    state.received_consumed = consumed;
    context.live.set(state.object, NUMBER_UNDECODED, size - consumed);
    return count;
};

// Images and the clipboard.

/// Sends `bytes` in base64 as it goes, so a large image is never held encoded.
const State.push_base64 := fn(state: *mut State, bytes: Slice(*u8)) -> Result(void, arena.OutOfMemory) {
    let mut position: u64 = 0;
    // The parts are a multiple of 3 bytes, so only the last one is padded.
    while position < bytes.count limit iterations bytes.count {
        let end := math.min(position + IMAGE_PART_BYTES, bytes.count);
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        state.push(encoding.base64_encode(context.temporary, bytes[position .. end])!);
        position = end;
    }
};

pub const ImageError := union {
    /// The terminal shows no images.
    not_supported;
    /// More than `IMAGE_PIXELS_MAX`. How many.
    too_large: u64;
    out_of_memory;
};

/// How many slots `image_draw` has.
pub const IMAGE_SLOTS_MAX: u64 = 64;

/// Draws an image, 4 bytes a pixel, red, green, blue and alpha, with its top left at a cell. It lies over the grid,
/// whose cells stay as they are. Each draw is a new image that stays until `images_clear`, unless it names a `slot`
/// from 1 to `IMAGE_SLOTS_MAX`: it then replaces what the last draw into that slot showed, so a picture that changes
/// every frame takes one place in the terminal and not a new one each time.
pub const Terminal.image_draw := fn(
    screen: *Terminal,
    column: u64,
    row: u64,
    pixels: Slice(*u8),
    width: u64,
    height: u64,
    slot: u64 = 0,
) -> Result(void, ImageError)
requires width > 0 and height > 0 and pixels.count == width * height * 4 and slot <= IMAGE_SLOTS_MAX
{
    let state := screen.open_state();
    if not state.capabilities.has_images {
        return .error(.not_supported);
    }
    if width * height > IMAGE_PIXELS_MAX {
        return .error(.too_large(width * height));
    }
    @trace("terminal.image") {
        let id := state.image_id(slot);
        context.live.set(state.object, NUMBER_IMAGES, state.image_next - state.image_first);
        state.push_move(column, row);
        let mut position: u64 = 0;
        while position < pixels.count limit iterations pixels.count {
            let end := math.min(position + IMAGE_PART_BYTES, pixels.count);
            state.push("\x1B_G");
            if position == 0 {
                // Four bytes a pixel, sent and shown at once, the cursor left where it is, and no answer.
                state.push("a=T,f=32,C=1,q=2,i=");
                state.push(id);
                state.push(",s=");
                state.push(width);
                state.push(",v=");
                state.push(height);
                state.push(",");
            }
            state.push(if end == pixels.count { "m=0;" } else { "m=1;" });
            state.push_base64(pixels[position .. end])!;
            state.push("\x1B\\");
            position = end;
        }
        state.flush();
        // The cursor is where the image is, and a frame always starts with a move.
    }
};

/// The id a draw puts its image under: the one its slot has drawn before, which the terminal then replaces, else a new
/// one.
const State.image_id := fn(state: *mut State, slot: u64) -> u32 {
    if slot > 0 and state.image_slots[slot - 1] != 0 {
        return state.image_slots[slot - 1];
    }
    let id := state.image_next;
    state.image_next += 1;
    if slot > 0 {
        state.image_slots[slot - 1] = id;
    }
    return id;
};

/// Takes the images of this screen away. The next frame draws the cells under them.
pub const Terminal.images_clear := fn(screen: *Terminal) {
    let state := screen.open_state();
    if state.images_remove() {
        state.flush();
        state.is_front_valid = false;
    }
};

const IMAGE_REMOVE := "\x1B_Ga=d,d=I,q=2,i=0000000000;\x1B\\";
const IMAGE_REMOVE_BYTES_MAX: u64 = IMAGE_REMOVE.count;
/// How many images a restore takes off in one write.
const IMAGE_REMOVE_BATCH: u64 = 64;
const IMAGE_REMOVE_BATCH_BYTES: u64 = IMAGE_REMOVE_BYTES_MAX * IMAGE_REMOVE_BATCH;
/// Where its number ends, which the zeros before it do not change.
const IMAGE_REMOVE_NUMBER_END: u64 = IMAGE_REMOVE.count - 3;

/// What takes one image off the terminal, made by hand, since a restore formats nothing.
const image_remove_text := fn(id: u32, room: *mut u8[IMAGE_REMOVE_BYTES_MAX]) -> Slice(*u8) {
    storage.copy(room[..], IMAGE_REMOVE.bytes());
    let mut rest := id;
    for back in u64.(1) ..= 10 {
        room[IMAGE_REMOVE_NUMBER_END - back] = '0' + convert.truncate(u8, rest % 10);
        rest /= 10;
    }
    return room[..];
};

/// Whether there were any. Each by its number, since another program may show some on the same terminal.
const State.images_remove := fn(state: *mut State) -> b8 {
    if state.image_first == state.image_next {
        return false;
    }
    for id in state.image_first .. state.image_next {
        let mut room: u8[IMAGE_REMOVE_BYTES_MAX] = .{};
        state.push_bytes(image_remove_text(id, &mut room));
    }
    state.image_first = state.image_next;
    state.image_slots = .{};
    context.live.set(state.object, NUMBER_IMAGES, 0);
    return true;
};

pub const ClipboardError := union {
    /// The grid is detached, so nobody's clipboard is behind it.
    not_supported;
    out_of_memory;
};

/// Puts `value` on the clipboard of the machine the terminal runs on, also over a remote shell. A terminal that cannot
/// ignores it, and nothing tells.
pub const Terminal.clipboard_set := fn(screen: *Terminal, value: String) -> Result(void, ClipboardError) {
    let state := screen.open_state();
    if state.options.is_detached {
        return .error(.not_supported);
    }
    // Encoded before the first byte goes out, so a failure leaves no half sequence.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let encoded := encoding.base64_encode(context.temporary, value.bytes())!;
    state.push("\x1B]52;c;");
    state.push(encoded);
    // More terminals take a bell for the end than the sequence made for it.
    state.push("\x07");
    state.flush();
};

/// Asks for the clipboard. The answer is a `.clipboard` of a later poll, or none: most terminals ask their user first,
/// and a refusal is silence.
pub const Terminal.clipboard_request := fn(screen: *Terminal) -> Result(void, ClipboardError) {
    let state := screen.open_state();
    if state.options.is_detached {
        return .error(.not_supported);
    }
    state.push("\x1B]52;c;?\x07");
    state.flush();
};
