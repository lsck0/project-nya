//! A line of dialogue that appears letter by letter, holds its breath at punctuation and can be skipped to its end.
//! Tags in the line change its speed, pause it, colour a stretch and shake one. It is read once, moves on by the steps
//! of the game's clock, so a paused game pauses it, and is shown as words, so every presenter has it.
//!
//! ```nya
//! let mut line := reveal.Reveal.parse("{color=accent}Lumen{/color}: the tide{pause=0.4} {shake}turns{/shake}!", memory)!;
//!
//! // Once a tick. What it returns is how often the voice sounds.
//! let blips := line.advance(&voice, tick_seconds);
//!
//! interface.reveal("line", &line, &voice, now_seconds);
//! if interface.button("skip") {
//!     line.skip();
//! }
//! ```
//!
//! The tags are `{speed=2}` and `{/speed}`, `{pause=0.4}` in seconds, `{color=accent}` with `text`, `dim`, `accent`,
//! `danger` or `#rrggbb`, and `{/color}`, `{shake}` and `{/shake}`. `{{` and `\{` stand for a brace, `\\` for a
//! backslash. Any other tag is an error, so a slip in a translation is found when it is read.
scope reveal;

const arena := scope "std/arena";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const speaker := scope "engine/speaker";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ Color } := scope "std/color";

const Interface := ui.Interface;

/// The most a tag may ask for: a multiple of the voice's rate, and a pause.
pub const SPEED_MAX: f32 = 16.0;
pub const PAUSE_SECONDS_MAX: f32 = 10.0;

/// How little may be missing from the time a letter costs, so that twenty steps of 0.05 s show ten letters at ten a
/// second and not nine.
const SLACK_SECONDS: f32 = 0.00001;

pub const Ink := union {
    text;
    dim;
    accent;
    danger;
    custom: Color;
};

/// Letters that share how they appear and look.
pub const Stretch := struct {
    /// In the bytes of `Reveal.content`.
    range: Range(u64);
    letters: u64;
    /// A multiple of the voice's rate.
    speed: f32;
    ink: Ink;
    is_shaking: b8;
};

pub const Run := union {
    letters: Stretch;
    /// In seconds.
    pause: f32;
};

/// What is wrong with a line and where, `expected a closing brace at byte 12`.
pub const ParseError := union {
    malformed: text.Unexpected;
    out_of_memory;
};

/// A line and how much of it is shown. A copy goes on by itself; what both show lies in the memory `parse` was given.
pub const Reveal := struct {
    /// Without the tags.
    content: String;
    runs: Slice(*Run);
    letters: u64;
    shown_bytes: u64 = 0;
    shown_letters: u64 = 0;
    /// The run that is appearing, and how many of its letters have.
    run: u64 = 0;
    run_letters: u64 = 0;
    /// Time that has passed and bought no letter yet.
    bank_seconds: f32 = 0.0;
    /// What is left of a pause.
    wait_seconds: f32 = 0.0;
};

/// What the next letter is written with: the tags that are open.
const Pen := struct {
    speed: f32 = 1.0;
    ink: Ink = .text;
    is_shaking: b8 = false;
};

const Parser := struct {
    markup: String;
    content: text.Buffer;
    runs: list.DynamicArray(Run);
    letters: u64 = 0;
    pen: Pen = .{};
    /// Where the open stretch begins in the content, and its letters.
    start: u64 = 0;
    start_letters: u64 = 0;
};

/// Nothing is shown yet. The line lies in `memory` and points at no byte of `markup`.
pub const Reveal.parse := fn(
    markup: String,
    memory: *mut arena.Arena = context.allocator,
    site: meta.Location = meta.caller(),
) -> Result(Reveal, ParseError) {
    let mut parser: Parser = .{
        markup,
        content = text.Buffer.create(memory, site),
        runs = list.DynamicArray.create(memory, site),
    };
    let bytes := markup.bytes();
    let mut at: u64 = 0;
    while at < bytes.count limit iterations bytes.count {
        let next: u8 = if at + 1 < bytes.count { bytes[at + 1] } else { 0 };
        let is_escape := (bytes[at] == '{' and next == '{') or (bytes[at] == '\\' and (next == '{' or next == '\\'));
        if is_escape {
            at += 1;
        }
        if bytes[at] != '{' or is_escape {
            let .some(letter) := markup[at..].first() else {
                break;
            };
            parser.content.write(letter)!;
            parser.letters += 1;
            at += text.encode(letter).count;
            continue;
        }
        let .some(length) := text.find(markup[at..], "}") else {
            return malformed(bytes.count, "a closing brace");
        };
        parser.tag_read(at + 1 .. at + length)!;
        at += length + 1;
    }
    parser.stretch_close()!;
    return .{ content = parser.content.view(), runs = parser.runs[..], letters = parser.letters };
};

const malformed := fn(offset: u64, expected: String) -> Result($T, ParseError) {
    return .error(.malformed(.{ offset, expected }));
};

/// Ends the open stretch, so that the next letter begins one with what the tags say by then.
const Parser.stretch_close := fn(parser: *mut Parser) -> Result(void, ParseError) {
    let range := parser.start .. parser.content.count;
    if range.start < range.end {
        parser.runs.push(
            .letters(
                .{
                    range,
                    letters = parser.letters - parser.start_letters,
                    speed = parser.pen.speed,
                    ink = parser.pen.ink,
                    is_shaking = parser.pen.is_shaking,
                },
            ),
        )!;
    }
    parser.start = range.end;
    parser.start_letters = parser.letters;
};

/// One tag, what stands between its braces.
const Parser.tag_read := fn(parser: *mut Parser, range: Range(u64)) -> Result(void, ParseError) {
    parser.stretch_close()!;
    let command := parser.markup[range];
    let pen := &mut parser.pen;
    if let .some((name, value)) := text.cut(command, '=') {
        let offset := range.start + name.count + 1;
        if name == "color" {
            pen.ink = ink_read(value, offset)!;
        } else if name == "speed" {
            // At 0 the line would never end.
            let speed := number_read(value, offset)!;
            if not (speed > 0.0 and speed <= SPEED_MAX) {
                return malformed(offset, "a speed above 0 and at most 16");
            }
            pen.speed = speed;
        } else if name == "pause" {
            let pause := number_read(value, offset)!;
            if not (pause >= 0.0 and pause <= PAUSE_SECONDS_MAX) {
                return malformed(offset, "a pause of 0 to 10 seconds");
            }
            parser.runs.push(.pause(pause))!;
        } else {
            return malformed(range.start, "color, speed or pause before the =");
        }
    } else if command == "/speed" {
        pen.speed = 1.0;
    } else if command == "/color" {
        pen.ink = .text;
    } else if command == "shake" {
        pen.is_shaking = true;
    } else if command == "/shake" {
        pen.is_shaking = false;
    } else {
        return malformed(range.start, "color=, speed=, pause=, shake or the end of one of them");
    }
};

const number_read := fn(value: String, offset: u64) -> Result(f32, ParseError) {
    return switch f32.parse(value) {
        case .value(number): { .value(number) };
        case .error: { malformed(offset, "a number") };
    };
};

const ink_read := fn(value: String, offset: u64) -> Result(Ink, ParseError) {
    if value == "text" {
        return .value(.text);
    } else if value == "dim" {
        return .value(.dim);
    } else if value == "accent" {
        return .value(.accent);
    } else if value == "danger" {
        return .value(.danger);
    }
    let bytes := value.bytes();
    if bytes.count != 7 or bytes[0] != '#' {
        return malformed(offset, "text, dim, accent, danger or #rrggbb");
    }
    let color := switch Color.from_hex(value) {
        case .value(read): { read };
        case .error(unexpected): { return malformed(offset + unexpected.offset, unexpected.expected); };
    };
    return .value(.custom(color));
};

/// Every letter is shown. True from the start for a line that has none.
pub const Reveal.is_done := fn(reveal: *Reveal) -> b8 {
    return reveal.shown_letters == reveal.letters;
};

/// Goes on by `seconds` and returns how often the voice sounds for what appeared. A long step shows several letters at
/// once: play one sound and not five, which would be one loud click. A voice of 0 letters a second shows the whole line,
/// its pauses left out, and sounds once.
pub const Reveal.advance := fn(reveal: *mut Reveal, voice: *speaker.Reveal, seconds: f32) -> u64
requires seconds >= 0.0
{
    if reveal.is_done() {
        return 0;
    }
    if voice.letters_per_second == 0.0 {
        reveal.skip();
        return if voice.blip == .none { 0 } else { 1 };
    }
    reveal.bank_seconds += seconds;
    let mut blips: u64 = 0;

    // Each round shows a letter or leaves a run behind.
    while not reveal.is_done() limit iterations reveal.letters + reveal.runs.count + 1 {
        if reveal.bank_seconds + SLACK_SECONDS < reveal.wait_seconds {
            reveal.wait_seconds -= reveal.bank_seconds;
            reveal.bank_seconds = 0.0;
            break;
        }
        reveal.bank_seconds = math.max(reveal.bank_seconds - reveal.wait_seconds, 0.0);
        reveal.wait_seconds = 0.0;
        switch reveal.runs[reveal.run] {
            case .pause(pause): {
                reveal.wait_seconds = pause;
                reveal.run += 1;
            };
            case .letters(stretch): {
                if reveal.run_letters == stretch.letters {
                    reveal.run += 1;
                    reveal.run_letters = 0;
                    continue;
                }
                let cost := 1.0 / (voice.letters_per_second * stretch.speed);
                if reveal.bank_seconds + SLACK_SECONDS < cost {
                    break;
                }
                reveal.bank_seconds = math.max(reveal.bank_seconds - cost, 0.0);
                if reveal.letter_show(voice) {
                    blips += 1;
                }
            };
        }
    }
    return blips;
};

/// Shows the next letter and sets the pause it earns. Whether the voice sounds for it.
const Reveal.letter_show := fn(reveal: *mut Reveal, voice: *speaker.Reveal) -> b8 {
    let at := reveal.shown_bytes;
    let .some(letter) := reveal.content[at..].first() else {
        return false;
    };
    reveal.shown_bytes += text.encode(letter).count;
    reveal.shown_letters += 1;
    reveal.run_letters += 1;
    if reveal.is_done() {
        reveal.skip();
    } else if reveal.is_space_at(reveal.shown_bytes) {
        reveal.wait_seconds = switch letter {
            case '.', '!', '?': { voice.stop_seconds };
            case ',', ';', ':': { voice.comma_seconds };
            case _: { 0.0 };
        };
    }
    if text.is_space(letter.value()) {
        return false;
    }
    return switch voice.blip {
        case .none: { false };
        case .letter: { true };
        case .word: { at == 0 or reveal.is_space_at(at - 1) };
    };
};

const Reveal.is_space_at := fn(reveal: *Reveal, offset: u64) -> b8 {
    return text.is_space(reveal.content.bytes()[offset]);
};

/// Shows all of it at once, without the pauses that were left.
pub const Reveal.skip := fn(reveal: *mut Reveal) {
    reveal.shown_bytes = reveal.content.count;
    reveal.shown_letters = reveal.letters;
    reveal.run = reveal.runs.count;
    reveal.run_letters = 0;
    reveal.bank_seconds = 0.0;
    reveal.wait_seconds = 0.0;
};

/// Hides all of it, to show the line once more.
pub const Reveal.rewind := fn(reveal: *mut Reveal) {
    *reveal = .{ content = reveal.content, runs = reveal.runs, letters = reveal.letters };
};

/// The line as words that wrap, each stretch in its colour. A word that is not shown yet keeps its room, so nothing moves
/// while the line grows. Letters shake by `now_seconds` where the presenter can move a letter, and stand still for a
/// player who asked for less motion.
pub const Interface.reveal := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    reveal: *Reveal,
    voice: *speaker.Reveal,
    now_seconds: f32,
    site: meta.Location = meta.caller(),
) {
    // Words stand one space apart, on every presenter as wide as its own space is.
    let gap := interface.text_width(interface.role(), " ") / interface.scale();
    if not interface.panel_begin(id, .{ direction = .flow, is_frameless = true, gap }, site) {
        return;
    }
    let bytes := reveal.content.bytes();
    let mut at: u64 = 0;
    // The runs are in the order of the content, so each word looks on from where the one before it left off.
    let mut run_next: u64 = 0;
    while at < bytes.count limit iterations bytes.count {
        if text.is_space(bytes[at]) {
            if bytes[at] == '\n' {
                interface.line_break();
            }
            at += 1;
            continue;
        }
        let mut end := at + 1;
        while end < bytes.count and not text.is_space(bytes[end]) limit iterations bytes.count {
            end += 1;
        }
        reveal.word_show(interface, at .. end, &mut run_next, voice, now_seconds);
        at = end;
    }
    interface.panel_end();
};

/// One word. Where its look changes inside, it is a row of pieces without a gap, so `Lumen,` keeps its comma.
/// `run_next` is the first run that may still reach a word, and moves on past those that end before this one.
const Reveal.word_show := fn(
    reveal: *Reveal,
    interface: *mut Interface($State, $presenter),
    word: Range(u64),
    run_next: *mut u64,
    voice: *speaker.Reveal,
    now_seconds: f32,
) {
    let mut is_row := false;
    for index in *run_next .. reveal.runs.count {
        let run := &reveal.runs[index];
        let .letters(stretch) := *run else {
            continue;
        };
        if stretch.range.end <= word.start {
            *run_next = index + 1;
            continue;
        }
        if stretch.range.start >= word.end {
            break;
        }
        let start := math.max(word.start, stretch.range.start);
        let end := math.min(word.end, stretch.range.end);
        if start >= end {
            continue;
        }
        if start == word.start and end < word.end {
            if not interface.panel_begin("", .{ direction = .row, is_frameless = true, gap = 0.0 }) {
                return;
            }
            is_row = true;
        }
        reveal.piece_show(interface, start .. end, &stretch, voice, now_seconds);
    }
    if is_row {
        interface.panel_end();
    }
};

const Reveal.piece_show := fn(
    reveal: *Reveal,
    interface: *mut Interface($State, $presenter),
    range: Range(u64),
    stretch: *Stretch,
    voice: *speaker.Reveal,
    now_seconds: f32,
) {
    // The room of the whole piece, so what follows stands where it will stand once this is shown.
    let role := interface.role();
    let look := interface.look();
    let width := math.ceil(interface.text_width(role, reveal.content[range]));
    let bounds := interface.place(.{ width, look.line_height(role) }, false);
    let shown := math.clamp(reveal.shown_bytes, range.start ..= range.end);
    if shown == range.start or not interface.is_drawn(bounds) {
        return;
    }
    let is_shaking := stretch.is_shaking and not interface.state.given.preferences.has_reduced_motion;
    let style := &look.style;
    let ink := switch stretch.ink {
        case .text: { style.text.normal };
        case .dim: { style.text_dim };
        case .accent: { style.accent };
        case .danger: { style.danger };
        case .custom(color): { color };
    };
    interface.draw(
        .{
            content = .label(
                .{
                    room = bounds.width,
                    shake = if is_shaking { interface.pixels(voice.shake) } else { 0.0 },
                    shake_time = now_seconds,
                },
            ),
            bounds,
            role,
            label = reveal.content[range.start .. shown],
            color = if interface.is_disabled() { style.text.disabled } else { ink },
        },
    );
};
