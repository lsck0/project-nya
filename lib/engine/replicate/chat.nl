//! What players write to each other. A line comes from a stranger and is drawn on everyone's screen, so it is one line
//! of visible characters or nothing: no control codes, nothing invisible, nothing that turns the rest of the line
//! around. Who wrote it is what the host knows and never what the message says.
scope chat;

const container := scope "std/container";
const error := scope "std/error";
const io := scope "std/io";
const list := scope "std/list";
const rate := scope "std/time/rate";
const text := scope "std/text";
const time := scope "std/time";
const frame := scope "engine/replicate/frame";

pub const TEXT_BYTES_MAX: u64 = 256;
pub const NAME_BYTES_MAX: u64 = 32;
/// How many lines a log keeps, the newest.
pub const LINES_KEPT: u64 = 64;
/// How much of a longer text is looked at. One of only invisible characters costs no more than this.
const LOOKED_AT_MAX: u64 = 2048;

/// Lines at once, and how long one takes to come back.
const BURST: f64 = 5.0;
const LINES_PER_SECOND: f64 = 1.0 / 1.5;

/// Text of at most `BYTES`, held in place.
pub const Line := struct(BYTES: u64) {
    bytes: list.Fixed(u8, BYTES) = .{};
};

pub const Line.view := fn(line: *Line($BYTES)) -> String {
    let bytes := line.bytes.view();
    return .{ start = bytes.start, count = bytes.count };
};

pub const Line.format := fn(line: *Line($BYTES), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(line.view())!;
};

pub const Text := Line(TEXT_BYTES_MAX);
pub const Name := Line(NAME_BYTES_MAX);

/// `source` as it may be shown, cut to `BYTES` between two characters. Empty when nothing visible is in it.
pub const cleaned := fn($BYTES: u64, source: String) -> Line(BYTES) {
    let mut line: Line(BYTES) = .{};
    let mut looked_at: u64 = 0;
    let mut is_gap := false;
    for character in source {
        let encoded := text.encode(character);
        looked_at += encoded.count;
        if looked_at > LOOKED_AT_MAX {
            break;
        }
        if is_hidden(character) {
            continue;
        }
        if is_gap_between(u32.(character)) {
            // Kept for the next visible one, so none stands at either end.
            is_gap = line.bytes.count > 0;
            continue;
        }
        let needed := encoded.count + (if is_gap { 1 } else { 0 });
        if line.bytes.count + needed > BYTES {
            break;
        }
        if is_gap {
            _ = line.bytes.push(' ');
            is_gap = false;
        }
        for index in 0 .. encoded.count {
            _ = line.bytes.push(encoded.bytes[index]);
        }
    }
    return line;
};

/// A space, or one of the marks that end a line: a tab, U+0085 and the separators of lines and of paragraphs.
const is_gap_between := fn(code: u32) -> b8 {
    return text.is_space(code) or code == 0x85 or code == 0x2028 or code == 0x2029;
};

/// Control codes other than spaces, characters without a width, marks that turn the direction of the text, and the
/// byte order mark.
const is_hidden := fn(character: char) -> b8 {
    let code := u32.(character);
    return switch code {
        case 0x00 ..= 0x08, 0x0E ..= 0x1F, 0x7F ..= 0x84, 0x86 ..= 0x9F: { true };
        case 0xAD, 0x061C, 0x180E, 0xFEFF: { true };
        case 0x200B ..= 0x200F, 0x202A ..= 0x202E, 0x2060 ..= 0x206F: { true };
        case _: { false };
    };
};

/// Holds one player to a pace a person can type at.
pub const Pace := struct {
    bucket: rate.TokenBucket = .{ tokens = BURST, refilled = .{} };
};

pub const Pace.allows := fn(pace: *mut Pace, now: time.Duration) -> b8 {
    return pace.bucket.take(now, LINES_PER_SECOND, BURST);
};

pub const Entry := struct {
    /// `.none` for the game's own words.
    from: ?frame.Player;
    name: Name;
    text: Text;
    at: time.Duration;
};

/// The last lines, for a window that shows them.
pub const Log := struct {
    entries: container.Ring(Entry, LINES_KEPT) = .{};
    /// Every line there ever was, so a window sees that one came while it was closed.
    count: u64 = 0;
};

/// `false` for a line with nothing to see in it, which is not kept.
pub const Log.push := fn(log: *mut Log, from: ?frame.Player, name: String, said: String) -> b8 {
    let line := cleaned(TEXT_BYTES_MAX, said);
    if line.bytes.count == 0 {
        return false;
    }
    let entry: Entry = .{ from, name = cleaned(NAME_BYTES_MAX, name), text = line, at = context.clock.elapsed() };
    _ = log.entries.push_overwriting(entry);
    log.count += 1;
    return true;
};
