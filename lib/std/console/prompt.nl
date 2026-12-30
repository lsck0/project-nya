//! The line a person types and what stands above it, for a terminal and for a game's overlay alike: the surface hands in
//! characters and keys and draws `lines`, `line` and `hint`.
scope prompt;

const arena := scope "std/arena";
const calls := scope "std/console/call";
const complete := scope "std/console/complete";
const container := scope "std/container";
const commands := scope "std/console/command";
const iter := scope "std/iter";
const line := scope "std/console/line";
const list := scope "std/list";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const names := scope "std/console/name";
const shell := scope "std/console/shell";
const storage := scope "std/memory";
const text := scope "std/text";

pub const LINES_MAX: u64 = 256;
pub const RECALLED_MAX: u64 = 32;
/// Commands of this prompt that hold their answer.
const WAITED_MAX: u64 = 8;
const CUT_MARK := "…";

const PROMPT: live.Kind = .{
    name = "console prompt",
    numbers = .{ .{ name = "lines", bound = .overwrites }, .{ name = "recalled", bound = .overwrites } },
};

/// What a line of the output is, for its colour.
pub const LineKind := enum u8 {
    /// What was typed.
    typed;
    answer;
    failure;
    /// The console's own word: what is followed, a script.
    notice;
};

pub const Line := struct {
    kind: LineKind = .answer;
    bytes: u8[shell.NOTICE_BYTES_MAX] = .{};
    count: u64 = 0;
};

pub const Line.words := fn(shown: *Line) -> String {
    return .{ start = &shown.bytes[0], count = shown.count };
};

/// A typed line, in a place of its own size.
const Typed := struct {
    bytes: u8[line.LINE_BYTES_MAX] = .{};
    count: u64 = 0;
};

const Typed.words := fn(typed: *Typed) -> String {
    return .{ start = &typed.bytes[0], count = typed.count };
};

const Typed.set := fn(typed: *mut Typed, words: String) {
    typed.count = 0;
    typed.append(words);
};

/// What does not fit is left out, a whole character at a time.
const Typed.append := fn(typed: *mut Typed, words: String) {
    let kept := text.truncate(words, line.LINE_BYTES_MAX - typed.count);
    storage.copy(typed.bytes[typed.count..][..kept.count], kept.bytes());
    typed.count += kept.count;
};

/// The bytes of one character, as the text they spell.
const encoded_words := fn(encoded: *text.Encoded) -> String {
    return .{ start = &encoded.bytes[0], count = encoded.count };
};

pub const Prompt := struct {
    console: shell.Console;
    caller: calls.Caller;
    object: live.Object = .{};
    typed: Typed = .{};
    /// The byte of `typed` the next character goes to.
    cursor: u64 = 0;
    /// What was typed before one looked back, which stands again once one has looked forward to the end.
    draft: Typed = .{};
    recalled: container.Ring(Typed, RECALLED_MAX) = .{};
    /// How many entries back one looks, 0 for the draft.
    back: u64 = 0;
    lines: container.Ring(Line, LINES_MAX) = .{};
    notice_next: u64 = 0;
    /// In the order they were entered.
    waited: list.Fixed(shell.Ticket, WAITED_MAX) = .{};
};

/// It is large, so it stands in `memory`.
pub const Prompt.create := fn(
    console: shell.Console,
    memory: *mut arena.Arena,
    caller: calls.Caller = calls.Caller.LOCAL,
    site: meta.Location = meta.caller(),
) -> Result(*mut Prompt, arena.OutOfMemory) {
    let prompt := memory.push(Prompt, site)!;
    *prompt = .{
        console,
        caller,
        object = context.live.open(&PROMPT, caller.name, site),
        notice_next = console.notices_count(),
    };
    context.live.capacity_set(prompt.object, 0, LINES_MAX);
    context.live.capacity_set(prompt.object, 1, RECALLED_MAX);
    return .value(prompt);
};

#resource.Release
pub const Prompt.close := fn(prompt: *mut Prompt, site: meta.Location = meta.caller()) {
    for ticket in prompt.waited.view() {
        prompt.console.release(*ticket);
    }
    context.live.close(prompt.object, site);
};

pub const Prompt.line := fn(prompt: *Prompt) -> String {
    return prompt.typed.words();
};

/// Puts characters in at the cursor, without those that control a terminal. What stood after the cursor is moved once,
/// inside the line, by as much as goes in.
pub const Prompt.insert := fn(prompt: *mut Prompt, words: String) {
    let rest := if prompt.cursor < prompt.typed.count { prompt.typed.count - prompt.cursor } else { 0 };
    let mut added: u64 = 0;
    for character in words {
        if let .some(encoded) := character_taken(character, prompt.cursor + added, rest) {
            added += encoded.count;
        }
    }
    if rest > 0 {
        storage.move(prompt.typed.bytes[..], prompt.cursor .. prompt.cursor + rest, prompt.cursor + added);
    }
    prompt.typed.count = prompt.cursor;
    for character in words {
        if let .some(encoded) := character_taken(character, prompt.typed.count, rest) {
            prompt.typed.append(encoded_words(&encoded));
        }
    }
    prompt.cursor = prompt.typed.count;
    prompt.typed.count += rest;
};

/// The character as bytes, where it goes in whole or not at all, so that what stood after the cursor still fits.
const character_taken := fn(character: char, written: u64, rest: u64) -> ?text.Encoded {
    if text.is_control(character.value()) {
        return .none;
    }
    let encoded := text.encode(character);
    let room := line.LINE_BYTES_MAX - written - rest;
    return if encoded.count <= room { .some(encoded) } else { .none };
};

pub const Prompt.set := fn(prompt: *mut Prompt, words: String) {
    prompt.typed.set("");
    prompt.cursor = 0;
    prompt.insert(words);
};

pub const Prompt.backspace := fn(prompt: *mut Prompt) {
    let end := prompt.cursor;
    prompt.left();
    prompt.cut(prompt.cursor, end);
};

pub const Prompt.delete := fn(prompt: *mut Prompt) {
    let start := prompt.cursor;
    prompt.right();
    prompt.cut(start, prompt.cursor);
};

/// Both on the boundary of a character.
const Prompt.cut := fn(prompt: *mut Prompt, start: u64, end: u64) {
    for index in end .. prompt.typed.count {
        prompt.typed.bytes[start + index - end] = prompt.typed.bytes[index];
    }
    prompt.typed.count -= end - start;
    prompt.cursor = start;
};

pub const Prompt.left := fn(prompt: *mut Prompt) {
    while prompt.cursor > 0 limit iterations 4 {
        prompt.cursor -= 1;
        if prompt.line().is_boundary(prompt.cursor) {
            break;
        }
    }
};

pub const Prompt.right := fn(prompt: *mut Prompt) {
    while prompt.cursor < prompt.typed.count limit iterations 4 {
        prompt.cursor += 1;
        if prompt.line().is_boundary(prompt.cursor) {
            break;
        }
    }
};

pub const Prompt.home := fn(prompt: *mut Prompt) {
    prompt.cursor = 0;
};

pub const Prompt.end := fn(prompt: *mut Prompt) {
    prompt.cursor = prompt.typed.count;
};

/// The line typed before the one that stands, and `next` the one after it, up to the draft.
pub const Prompt.previous := fn(prompt: *mut Prompt) {
    if prompt.back == prompt.recalled.count {
        return;
    }
    if prompt.back == 0 {
        prompt.draft.set(prompt.typed.words());
    }
    prompt.back += 1;
    prompt.typed.set(prompt.recalled[prompt.recalled.count - prompt.back].words());
    prompt.end();
};

pub const Prompt.next := fn(prompt: *mut Prompt) {
    if prompt.back == 0 {
        return;
    }
    prompt.back -= 1;
    if prompt.back == 0 {
        prompt.typed.set(prompt.draft.words());
    } else {
        prompt.typed.set(prompt.recalled[prompt.recalled.count - prompt.back].words());
    }
    prompt.end();
};

/// What the word at the cursor may become. It stands until `context.temporary` is reset.
pub const Prompt.hint := fn(prompt: *Prompt) -> Result(complete.Hint, line.LineError) {
    let before := text.get(prompt.line(), 0 .. prompt.cursor).or("");
    return complete.hint(prompt.console, &prompt.caller, before, context.temporary);
};

/// Completes the word as far as every candidate agrees, and puts a space after the only one.
pub const Prompt.complete := fn(prompt: *mut Prompt) {
    let .value(hint) := prompt.hint() else {
        return;
    };
    if hint.candidates.items.count == 1 and hint.candidates.left_out == 0 {
        prompt.accept(&hint, hint.candidates.items[0]);
    } else if hint.candidates.left_out == 0 {
        let common := hint.candidates.common();
        if common.count > hint.candidates.prefix.count {
            prompt.cut(hint.start, prompt.cursor);
            prompt.insert(common);
        }
    }
};

/// Takes one of the candidates the person chose.
pub const Prompt.accept := fn(prompt: *mut Prompt, hint: *complete.Hint, candidate: names.Candidate) {
    let word := line.quoted(candidate.word, context.temporary).or(candidate.word);
    prompt.cut(math.min(hint.start, prompt.cursor), prompt.cursor);
    prompt.insert(word);
    prompt.insert(" ");
};

/// Hands the line to the console, whose next tick runs it, and begins an empty one.
pub const Prompt.enter := fn(prompt: *mut Prompt) {
    let words := text.trim(prompt.line());
    prompt.back = 0;
    if words.count > 0 {
        // One that may hold a secret is shown nowhere and not recalled, also where it is refused: a password typed after a
        // wrong command, or in place of one.
        let holds_secret := commands.is_secret_line(words);
        let taken := prompt.console.submit(prompt.caller, words);
        prompt.show(.typed, if holds_secret { "> <redacted>" } else { f"> {words}" });
        if not holds_secret {
            prompt.remember(words);
        }
        switch taken {
            case .value(ticket): { prompt.wait_for(ticket); };
            case .error(refused): { prompt.show(.failure, f"error: {refused}"); };
        }
    }
    prompt.typed.count = 0;
    prompt.cursor = 0;
};

const Prompt.remember := fn(prompt: *mut Prompt, words: String) {
    if prompt.recalled.count > 0 and prompt.recalled[prompt.recalled.count - 1].words() == words {
        return;
    }
    let mut kept: Typed = .{};
    kept.set(words);
    _ = prompt.recalled.push_overwriting(kept);
    context.live.set(prompt.object, 1, prompt.recalled.count);
};

/// With all places taken, the oldest is given up, and the command cancelled if it still holds.
const Prompt.wait_for := fn(prompt: *mut Prompt, ticket: shell.Ticket) {
    let console := prompt.console;
    prompt.waited.retain(fn[console](held) console.is_open(*held));
    if prompt.waited.count == WAITED_MAX {
        console.release(prompt.waited.remove(0));
        prompt.show(.failure, "error: the oldest command that was waited for is given up");
    }
    if prompt.waited.push(ticket) is .error(_) {
        unreachable("one was just given up");
    }
};

/// Shows what was answered since the last call and what the console said to this caller. Once a frame, after
/// `Console.tick`.
pub const Prompt.tick := fn(prompt: *mut Prompt) {
    let mut index: u64 = 0;
    for _ in 0 .. WAITED_MAX {
        if index >= prompt.waited.count {
            break;
        }
        let ticket := prompt.waited[index];
        let .some(answer) := prompt.console.answer(ticket) else {
            if prompt.console.is_open(ticket) {
                index += 1;
            } else {
                _ = prompt.waited.remove(index);
            }
            continue;
        };
        let is_done := answer.status is .done;
        for (row, words) in text.lines(answer.text) |> iter.enumerate() {
            let prefix := if is_done or row > 0 { "" } else { "error: " };
            prompt.show(if is_done { .answer } else { .failure }, f"{prefix}{words}");
        }
        for attachment in answer.attachments {
            prompt.show(.answer, f"file {attachment.path}");
        }
        prompt.console.release(ticket);
        _ = prompt.waited.remove(index);
    }
    while let .some(notice) := prompt.console.notice_take(
        &prompt.caller,
        &mut prompt.notice_next,
    ) limit iterations shell.NOTICES_MAX {
        prompt.show(.notice, notice.words());
        prompt.notice_next = notice.sequence + 1;
    }
};

/// Adds one line to what stands above. What controls a terminal is left out, and a line longer than there is room ends in
/// `…`.
pub const Prompt.show := fn(prompt: *mut Prompt, kind: LineKind, words: String) {
    let mut shown: Line = .{ kind };
    for character in words {
        if text.is_control(character.value()) {
            continue;
        }
        let encoded := text.encode(character);
        if shown.count + encoded.count + CUT_MARK.count > shell.NOTICE_BYTES_MAX {
            shown.append(CUT_MARK);
            break;
        }
        shown.append(encoded_words(&encoded));
    }
    _ = prompt.lines.push_overwriting(shown);
    context.live.set(prompt.object, 0, prompt.lines.count);
};

const Line.append := fn(shown: *mut Line, words: String) {
    storage.copy(shown.bytes[shown.count..][..words.count], words.bytes());
    shown.count += words.count;
};

pub const Prompt.clear := fn(prompt: *mut Prompt) {
    prompt.lines.clear();
    context.live.set(prompt.object, 0, 0);
};
