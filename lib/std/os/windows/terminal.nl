//! The standard streams and the console behind them. It draws and answers by the escape sequences of xterm since
//! Windows 10, so one decoder serves here too. `std/terminal` is the module over it.
scope terminal;

const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const math := scope "std/math";
const screens := scope "std/terminal";
const storage := scope "std/memory";
const text := scope "std/text";

const INPUT: u32 = 0xFFFFFFF6;
const OUTPUT: u32 = 0xFFFFFFF5;
const ERROR: u32 = 0xFFFFFFF4;

/// Keys as signals, whole lines and echo.
const INPUT_COOKED: u32 = 1 | 2 | 4;
const INPUT_SEQUENCES: u32 = 0x200;
/// Control characters and sequences obeyed.
const OUTPUT_SEQUENCES: u32 = 1 | 4;
/// With it, the cell at the bottom right would scroll the screen whenever it is drawn.
const OUTPUT_WRAPS: u32 = 2;

const CODE_PAGE_UTF8: u32 = 65001;

const RECORDS_MAX: u64 = 64;
/// A sequence below has 6 bytes at most, a character 4.
const RECORD_BYTES_MAX: u64 = 8;
const WRITE_BYTES_MAX: u64 = 0x10000;
const LINE_UNITS_MAX: u64 = 1024;
/// Of UTF-8 from one unit of UTF-16.
const UNIT_BYTES_MAX: u64 = 3;

const EVENT_KEY: u16 = 1;

const ALT_PRESSED: u32 = 1 | 2;
const CONTROL_PRESSED: u32 = 4 | 8;
const SHIFT_PRESSED: u32 = 0x10;

const MODIFIER_SHIFT: u8 = 1;
const MODIFIER_ALT: u8 = 2;
const MODIFIER_CONTROL: u8 = 4;

/// Ctrl and Z first on a line, the end of the input.
const END_OF_INPUT: u16 = 0x1A;

/// A key without a character: `ESC [ letter`, or `ESC [ number ~`.
const KeySequence := struct {
    key: u16;
    number: u8 = 1;
    last: u8 = '~';
};

const KEYS: Slice(*KeySequence) = .{
    .{ key = 0x26, last = 'A' },
    .{ key = 0x28, last = 'B' },
    .{ key = 0x27, last = 'C' },
    .{ key = 0x25, last = 'D' },
    .{ key = 0x24, last = 'H' },
    .{ key = 0x23, last = 'F' },
    .{ key = 0x70, last = 'P' },
    .{ key = 0x71, last = 'Q' },
    .{ key = 0x72, last = 'R' },
    .{ key = 0x73, last = 'S' },
    .{ key = 0x2D, number = 2 },
    .{ key = 0x2E, number = 3 },
    .{ key = 0x21, number = 5 },
    .{ key = 0x22, number = 6 },
    .{ key = 0x74, number = 15 },
    .{ key = 0x75, number = 17 },
    .{ key = 0x76, number = 18 },
    .{ key = 0x77, number = 19 },
    .{ key = 0x78, number = 20 },
    .{ key = 0x79, number = 21 },
    .{ key = 0x7A, number = 23 },
    .{ key = 0x7B, number = 24 },
};

/// `INPUT_RECORD` with its key event, the largest of its kinds.
@c_layout
const Record := struct {
    event: u16 = 0;
    is_down: s32 = 0;
    repeat_count: u16 = 0;
    key: u16 = 0;
    scan_code: u16 = 0;
    unit: u16 = 0;
    control_state: u32 = 0;
};

/// `CONSOLE_SCREEN_BUFFER_INFO`.
@c_layout
const BufferInformation := struct {
    size: s16[2] = .{};
    cursor: s16[2] = .{};
    attributes: u16 = 0;
    left: s16 = 0;
    top: s16 = 0;
    right: s16 = 0;
    bottom: s16 = 0;
    largest: s16[2] = .{};
};

@c_import(.{ library = "kernel32", symbol = "GetStdHandle" })
const get_std_handle: fn(which: u32) -> u64;

@c_import(.{ library = "kernel32", symbol = "GetConsoleMode" })
const get_console_mode: fn(handle: u64, mode: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "SetConsoleMode" })
const set_console_mode: fn(handle: u64, mode: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetConsoleOutputCP" })
const get_console_output_code_page: fn() -> u32;

@c_import(.{ library = "kernel32", symbol = "SetConsoleOutputCP" })
const set_console_output_code_page: fn(code_page: u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetConsoleScreenBufferInfo" })
const get_console_screen_buffer_info: fn(handle: u64, information: *mut BufferInformation) -> s32;

@c_import(.{ library = "kernel32", symbol = "GetNumberOfConsoleInputEvents" })
const get_number_of_console_input_events: fn(handle: u64, count: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "ReadConsoleInputW" })
const read_console_input: fn(handle: u64, records: *mut Record, count: u32, read: *mut u32) -> s32;

@c_import(.{ library = "kernel32", symbol = "ReadConsoleW" })
const read_console: fn(handle: u64, units: *mut u16, count: u32, read: *mut u32, control: ?*u8) -> s32;

@c_import(.{ library = "kernel32", symbol = "ReadFile" })
const read_file: fn(handle: u64, into: *mut u8, count: u32, read: *mut u32, overlapped: ?*mut u8) -> s32;

@c_import(.{ library = "kernel32", symbol = "WriteFile" })
const write_file: fn(handle: u64, from: *u8, count: u32, written: *mut u32, overlapped: ?*mut u8) -> s32;

const handle_of := fn(stream: screens.Stream) -> u64 {
    return get_std_handle(
        switch stream {
            case .output: { OUTPUT };
            case .error_output: { ERROR };
        },
    );
};

/// The mode of a console, which no other handle has.
const mode_of := fn(handle: u64) -> ?u32 {
    let mut mode: u32 = 0;
    return if get_console_mode(handle, &mut mode) == 0 { .none } else { .some(mode) };
};

pub const input_is_terminal := fn(_: *mut screens.Input) -> b8 {
    return mode_of(get_std_handle(INPUT)) is .some(_);
};

pub const output_is_terminal := fn(_: *mut screens.Output, stream: screens.Stream) -> b8 {
    return mode_of(handle_of(stream)) is .some(_);
};

pub const read := fn(table: *mut screens.Input, into: Slice(*mut u8)) -> Result(u64, screens.Failure) {
    let handle := get_std_handle(INPUT);
    // Less than a character's bytes cannot take what a console gives.
    if mode_of(handle) is .some(_) and into.count >= 2 * UNIT_BYTES_MAX {
        return line_read(table, handle, into);
    }
    if into.count == 0 {
        return 0;
    }
    let mut count: u32 = 0;
    if read_file(handle, into.start, convert.saturate(u32, into.count), &mut count, .none) == 0 {
        let refused := code.last();
        // A pipe whose writer closed it is at its end.
        return if refused == code.BROKEN_PIPE { 0 } else { .error(.{ operation = .read, code = refused }) };
    }
    return count;
};

/// From a console as UTF-16, since read as bytes it gives a zero for every character past ASCII on older systems.
const line_read := fn(table: *mut screens.Input, handle: u64, into: Slice(*mut u8)) -> Result(u64, screens.Failure) {
    let mut units: u16[LINE_UNITS_MAX] = .{};
    units[0] = table.surrogate;
    let kept: u64 = if table.surrogate == 0 { 0 } else { 1 };
    table.surrogate = 0;
    let room := units[kept .. math.min(units.count, into.count / UNIT_BYTES_MAX)];
    let mut read_count: u32 = 0;
    if read_console(handle, room.start, convert.exact(u32, room.count), &mut read_count, .none) == 0 {
        return .error(.{ operation = .read, code = code.last() });
    }
    if read_count > 0 and room[0] == END_OF_INPUT {
        return 0;
    }
    let mut count := kept + read_count;
    // Its other half comes first in the next read.
    if count > 1 and is_first_half(units[count - 1]) {
        table.surrogate = units[count - 1];
        count -= 1;
    }
    return code.wide_read(units[..count], into);
};

const is_first_half := fn(unit: u16) -> b8 {
    return unit >= 0xD800 and unit < 0xDC00;
};

/// The records of the console, no more than wait, as a read of bytes stops the frame when only a key's release or a
/// change of focus is there.
pub const read_waiting := fn(table: *mut screens.Input, into: Slice(*mut u8)) -> u64 {
    let handle := get_std_handle(INPUT);
    let mut used: u64 = 0;
    // Each round takes a record at least, and a console holds back what has no room yet.
    loop limit iterations into.count + 1 {
        let mut waiting: u32 = 0;
        let room := math.min((into.count - used) / RECORD_BYTES_MAX, RECORDS_MAX);
        if room == 0 or get_number_of_console_input_events(handle, &mut waiting) == 0 or waiting == 0 {
            break;
        }
        let mut records: Record[RECORDS_MAX] = .{};
        let mut count: u32 = 0;
        let wanted := convert.exact(u32, math.min(room, waiting));
        if read_console_input(handle, records[..].start, wanted, &mut count) == 0 or count == 0 {
            break;
        }
        for record in records[..count] {
            if record.event != EVENT_KEY or record.is_down == 0 {
                continue;
            }
            let encoded := key_encode(table, record);
            for _ in 0 .. math.max(record.repeat_count, 1) {
                if used + encoded.count > into.count {
                    break;
                }
                storage.copy(into[used .. used + encoded.count], encoded.bytes[..encoded.count]);
                used += encoded.count;
            }
        }
    }
    return used;
};

const EncodedKey := struct {
    bytes: u8[RECORD_BYTES_MAX] = .{};
    count: u64 = 0;
};

const EncodedKey.push := fn(encoded: *mut EncodedKey, byte: u8) {
    encoded.bytes[encoded.count] = byte;
    encoded.count += 1;
};

/// What xterm sends for the key, nothing for one that is only held, like shift.
const key_encode := fn(table: *mut screens.Input, record: Record) -> EncodedKey {
    let mut encoded: EncodedKey = .{};
    let modifiers := modifiers_of(record.control_state);
    if record.unit == 0 {
        for sequence in KEYS {
            if sequence.key == record.key {
                return sequence_encode(sequence, modifiers);
            }
        }
        return encoded;
    }
    // The console gives the tab alone.
    if record.unit == '\t' and modifiers == MODIFIER_SHIFT {
        encoded.push('\x1B');
        encoded.push('[');
        encoded.push('Z');
        return encoded;
    }

    let first := table.surrogate;
    // Whatever comes, a half that stood before it is used up.
    table.surrogate = 0;
    if is_first_half(record.unit) {
        table.surrogate = record.unit;
        return encoded;
    }
    let mut number: u32 = record.unit;
    if number >= 0xDC00 and number < 0xE000 {
        if first == 0 {
            return encoded;
        }
        number = 0x10000 + ((u32.(first) - 0xD800) << 10) + (number - 0xDC00);
    }
    let character := text.encode(char.from(number).or('\u{FFFD}'));
    for byte in character.bytes[..character.count] {
        encoded.push(byte);
    }
    return encoded;
};

const modifiers_of := fn(state: u32) -> u8 {
    let mut modifiers: u8 = 0;
    if (state & SHIFT_PRESSED) != 0 {
        modifiers |= MODIFIER_SHIFT;
    }
    if (state & ALT_PRESSED) != 0 {
        modifiers |= MODIFIER_ALT;
    }
    if (state & CONTROL_PRESSED) != 0 {
        modifiers |= MODIFIER_CONTROL;
    }
    return modifiers;
};

const sequence_encode := fn(sequence: KeySequence, modifiers: u8) -> EncodedKey {
    let mut encoded: EncodedKey = .{};
    encoded.push('\x1B');
    encoded.push('[');
    if modifiers != 0 or sequence.last == '~' {
        if sequence.number >= 10 {
            encoded.push('0' + sequence.number / 10);
        }
        encoded.push('0' + sequence.number % 10);
    }
    if modifiers != 0 {
        encoded.push(';');
        encoded.push('1' + modifiers);
    }
    encoded.push(sequence.last);
    return encoded;
};

pub const raw_begin := fn(_: *mut screens.Input) -> Result(screens.Saved, screens.Failure) {
    let input := get_std_handle(INPUT);
    let output := get_std_handle(OUTPUT);
    let .some(input_mode) := mode_of(input) else {
        return .error(.{ operation = .raw_mode, code = code.last() });
    };
    let .some(output_mode) := mode_of(output) else {
        return .error(.{ operation = .raw_mode, code = code.last() });
    };
    if set_console_mode(input, input_mode & ~INPUT_COOKED | INPUT_SEQUENCES) == 0 {
        return .error(.{ operation = .raw_mode, code = code.last() });
    }
    if set_console_mode(output, (output_mode | OUTPUT_SEQUENCES) & ~OUTPUT_WRAPS) == 0 {
        let refused := code.last();
        let _ := set_console_mode(input, input_mode);
        return .error(.{ operation = .raw_mode, code = refused });
    }
    let mut saved: screens.Saved = .{};
    saved.words[0] = input_mode;
    saved.words[1] = output_mode;
    saved.words[2] = get_console_output_code_page();
    let _ := set_console_output_code_page(CODE_PAGE_UTF8);
    return saved;
};

pub const raw_end := fn(_: *mut screens.Input, saved: *screens.Saved) {
    // The console may be gone, and then nobody is left to tell.
    let _ := set_console_mode(get_std_handle(INPUT), saved.words[0]);
    let _ := set_console_mode(get_std_handle(OUTPUT), saved.words[1]);
    if saved.words[2] != 0 {
        let _ := set_console_output_code_page(saved.words[2]);
    }
};

/// Of the window. The buffer behind it is taller and scrolls.
pub const size := fn(_: *mut screens.Output) -> ?screens.Size {
    let mut found: BufferInformation = .{};
    if get_console_screen_buffer_info(get_std_handle(OUTPUT), &mut found) == 0 {
        return .none;
    }
    let columns := s32.(found.right) - found.left + 1;
    let rows := s32.(found.bottom) - found.top + 1;
    if columns <= 0 or rows <= 0 {
        return .none;
    }
    return .some(.{ columns = convert.exact(u64, columns), rows = convert.exact(u64, rows) });
};

pub const write := fn(
    _: *mut screens.Output,
    stream: screens.Stream,
    bytes: Slice(*u8),
) -> Result(u64, screens.Failure) {
    if bytes.count == 0 {
        return 0;
    }
    let mut written: u32 = 0;
    let count := convert.exact(u32, math.min(bytes.count, WRITE_BYTES_MAX));
    if write_file(handle_of(stream), bytes.start, count, &mut written, .none) == 0 or written == 0 {
        return .error(.{ operation = .write, code = code.last() });
    }
    return written;
};
