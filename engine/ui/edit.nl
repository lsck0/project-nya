//! Editing one line of text: the caret and what is selected, what the keys do, the steps an undo takes back, and where
//! a caret stands when the line runs both ways. It draws nothing and knows no font: the one who calls hands in how wide
//! the front of a text is.
scope edit;

const bidi := scope "std/text/bidi";
const core := scope "engine/ui/core";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";

pub const UNDO_STEPS_MAX: u64 = 256;
pub const UNDO_BYTES_MAX: u64 = 131072;
/// Of a field a program sets no bound for.
pub const FIELD_BYTES_MAX: u64 = 256;
pub const SPANS_MAX: u64 = 4;
pub const DECIMALS_MAX: u64 = 9;

pub const DOUBLE_CLICK_SECONDS: f64 = 0.35;
const MASK := "*";

/// Text a field edits, wherever it lies.
pub const Target := struct {
    storage: Storage;
    bytes_max: u64;
};

const Storage := union {
    /// It grows in its arena.
    buffer: *mut text.Buffer;
    inline: struct { bytes: Slice(*mut u8); count: *mut u64; };
};

pub const target_of := fn(value: *mut text.Buffer, bytes_max: u64) -> Target {
    return .{ storage = .{ buffer = value }, bytes_max };
};

pub const target_of := fn(value: *mut text.Fixed($capacity), bytes_max: u64) -> Target {
    return .{
        storage = .{ inline = .{ bytes = value.bytes[..], count = &mut value.count } },
        bytes_max = math.min(bytes_max, capacity),
    };
};

pub const Target.view := fn(target: *Target) -> String {
    return switch target.storage {
        case .buffer(buffer) { buffer.view() }
        case .inline(held) { text.from_utf8(held.bytes[..*held.count]).or("") }
    };
};

/// What its storage takes, whatever more is refused of what is typed: a text that was there once may come back.
const Target.room := fn(target: *Target) -> u64 {
    return switch target.storage {
        case .buffer(_) { u64.maximum }
        case .inline(held) { held.bytes.count }
    };
};

/// Puts `added` in the place of `range`. False when the arena of a buffer is full, and then nothing changed.
const Target.replace := fn(target: *mut Target, range: Range(u64), added: String) -> b8 {
    let rest := target.view().count - range.end;
    switch target.storage {
        case .buffer(buffer) {
            let old := buffer.view();
            let count := range.start + added.count + rest;
            // Both can fail, and neither touches what is there.
            let has_room := count <= old.count or buffer.reserve(count - old.count) is .value(_);
            let .value(kept) := buffer.view().copy(context.temporary) else {
                return false;
            };
            if not has_room {
                return false;
            }
            buffer.reset();
            return buffer.write(kept[..range.start]) is .value(_)
                and buffer.write(added) is .value(_)
                and buffer.write(kept[range.end..]) is .value(_);
        }
        case .inline(held) {
            let to := range.start + added.count;
            if to < range.end {
                copy_forward(held.bytes, to, held.bytes[range.end .. range.end + rest]);
            } else if to > range.end {
                let mut left := rest;
                while left > 0 limit iterations held.bytes.count {
                    left -= 1;
                    held.bytes[to + left] = held.bytes[range.end + left];
                }
            }
            copy_forward(held.bytes, range.start, added.bytes());
            *held.count = to + rest;
            return true;
        }
    }
};

const copy_forward := fn(to: Slice(*mut u8), at: u64, bytes: Slice(*u8)) {
    for index in 0 .. bytes.count {
        to[at + index] = bytes[index];
    }
};

/// `value` with a fixed number of digits behind the point, in `context.temporary`.
pub const decimals_text := fn(value: f64, decimals: u64) -> String
requires decimals <= DECIMALS_MAX
{
    return switch decimals {
        case 0 { f"{value:.0}" }
        case 1 { f"{value:.1}" }
        case 2 { f"{value:.2}" }
        case 3 { f"{value:.3}" }
        case 4 { f"{value:.4}" }
        case 5 { f"{value:.5}" }
        case 6 { f"{value:.6}" }
        case 7 { f"{value:.7}" }
        case 8 { f"{value:.8}" }
        case _ { f"{value:.9}" }
    };
};

/// What a field needs beside its text: which one has the keyboard, and where in it.
pub const Editor := struct {
    /// The field that is typed into, 0 for none.
    owner: u64 = 0;
    caret: u64 = 0;
    /// The other end of the selection.
    anchor: u64 = 0;
    scroll: f32 = 0.0;
    is_dragging: b8 = false;
    clicked: u64 = 0;
    click_seconds: f64 = -1.0e9;
    history: History = .{};
};

pub const Editor.start := fn(editor: *mut Editor, owner: u64, caret: u64) {
    editor.owner = owner;
    editor.scroll = 0.0;
    editor.is_dragging = false;
    editor.caret_set(caret, false);
};

pub const Editor.caret_set := fn(editor: *mut Editor, offset: u64, keeps_anchor: b8) {
    editor.caret = offset;
    if not keeps_anchor {
        editor.anchor = offset;
    }
};

pub const Editor.selection := fn(editor: *Editor, count: u64) -> Range(u64) {
    return math.min(math.min(editor.caret, editor.anchor), count)
        .. math.min(math.max(editor.caret, editor.anchor), count);
};

/// The program may have shortened the text since the last pass.
pub const Editor.clamp := fn(editor: *mut Editor, words: String) {
    editor.caret = boundary_before(words, editor.caret);
    editor.anchor = boundary_before(words, editor.anchor);
};

const boundary_before := fn(words: String, offset: u64) -> u64 {
    let mut at := math.min(offset, words.count);
    while not words.is_boundary(at) limit iterations text.CHARACTER_BYTES_MAX {
        at -= 1;
    }
    return at;
};

// Moving in words.

/// Every byte of a character beyond ASCII is part of a word, so a word of any script moves as one.
const is_word_byte := fn(byte: u8) -> b8 {
    return byte >= 0x80 or byte == '_' or text.is_letter_or_digit(u32.(byte));
};

pub const previous_of := fn(words: String, offset: u64) -> u64 {
    return if offset == 0 { 0 } else { boundary_before(words, offset - 1) };
};

pub const next_of := fn(words: String, offset: u64) -> u64 {
    let .some(character) := words[offset..].first() else {
        return words.count;
    };
    return offset + text.encode(character).count;
};

pub const word_start := fn(words: String, offset: u64) -> u64 {
    let bytes := words.bytes();
    let mut at := offset;
    while at > 0 and not is_word_byte(bytes[at - 1]) limit iterations words.count + 1 {
        at -= 1;
    }
    while at > 0 and is_word_byte(bytes[at - 1]) limit iterations words.count + 1 {
        at -= 1;
    }
    return at;
};

pub const word_end := fn(words: String, offset: u64) -> u64 {
    let bytes := words.bytes();
    let mut at := offset;
    while at < bytes.count and not is_word_byte(bytes[at]) limit iterations words.count + 1 {
        at += 1;
    }
    while at < bytes.count and is_word_byte(bytes[at]) limit iterations words.count + 1 {
        at += 1;
    }
    return at;
};

// Changing it.

pub const Kind := enum u8 {
    typed;
    erased_back;
    erased_forward;
    /// A paste, a cut or a program's own change, each a step of its own.
    other;
};

/// Puts as much of `added` as fits in the place of `range` and returns where it ends. A recorded change can be undone.
pub const Editor.replace := fn(
    editor: *mut Editor,
    target: *mut Target,
    range: Range(u64),
    added: String,
    kind: Kind,
    is_recorded: b8,
) -> u64 {
    let before := target.view();
    let kept := before.count - (range.end - range.start);
    let fitting := text.truncate(added, if target.bytes_max > kept { target.bytes_max - kept } else { 0 });
    if range.start == range.end and fitting.count == 0 {
        return range.start;
    }
    if is_recorded {
        editor.history_record(before, range, fitting, kind);
    }
    if not target.replace(range, fitting) {
        // Nothing changed, so nothing is to be taken back.
        editor.history = .{};
        return range.end;
    }
    return range.start + fitting.count;
};

pub const Editor.selection_replace := fn(
    editor: *mut Editor,
    target: *mut Target,
    added: String,
    kind: Kind,
    is_recorded: b8,
) {
    let range := editor.selection(target.view().count);
    editor.caret_set(editor.replace(target, range, added, kind, is_recorded), false);
};

// The steps back.

const Edit := struct {
    at: u64;
    removed: u64;
    inserted: u64;
    /// Of what it removed in the log, what it inserted right after.
    offset: u64;
    caret_before: u64;
    anchor_before: u64;
    kind: Kind;
};

/// Of the field that was edited last, and gone once another one is.
const History := struct {
    owner: u64 = 0;
    edits: list.Fixed(Edit, UNDO_STEPS_MAX) = .{};
    /// Those before it are done, those from it on were undone.
    position: u64 = 0;
    log: u8[UNDO_BYTES_MAX] = .{};
    used: u64 = 0;
};

const History.write := fn(history: *mut History, at: u64, bytes: Slice(*u8)) {
    copy_forward(history.log[..], at, bytes);
};

const Editor.history_record := fn(editor: *mut Editor, before: String, range: Range(u64), added: String, kind: Kind) {
    let history := &mut editor.history;
    if history.owner != editor.owner {
        history_clear(history);
        history.owner = editor.owner;
    }
    // Whatever was undone is gone once something new is written.
    if history.position < history.edits.count {
        history.edits.truncate(history.position);
        history.used = if history.position > 0 {
            let kept := &history.edits[history.position - 1];
            kept.offset + kept.removed + kept.inserted
        } else {
            0
        };
    }
    let removed := before[range.start .. range.end].bytes();
    if history.joins(range.start, removed, added, kind) {
        return;
    }
    // What the whole log cannot hold cannot be undone, and neither can anything before it.
    let needed := removed.count + added.count;
    if needed > UNDO_BYTES_MAX {
        history_clear(history);
        return;
    }
    for _ in 0 .. history.edits.count {
        if history.edits.count == UNDO_STEPS_MAX or history.used + needed > UNDO_BYTES_MAX {
            history_drop_first(history);
        }
    }
    let is_kept := history.edits.push(
        .{
            at = range.start,
            removed = removed.count,
            inserted = added.count,
            offset = history.used,
            caret_before = editor.caret,
            anchor_before = editor.anchor,
            kind,
        },
    ) is .value(_);
    assert is_kept;
    history.write(history.used, removed);
    history.write(history.used + removed.count, added.bytes());
    history.used += needed;
    history.position = history.edits.count;
};

const history_clear := fn(history: *mut History) {
    history.owner = 0;
    history.edits.clear();
    history.position = 0;
    history.used = 0;
};

const history_drop_first := fn(history: *mut History) {
    let first := history.edits.remove(0);
    let dropped := first.removed + first.inserted;
    copy_forward(history.log[..], 0, history.log[dropped .. history.used]);
    history.used -= dropped;
    for edit in &mut history.edits {
        edit.offset -= dropped;
    }
};

/// Makes the change part of the last step where a person would call it one: a word typed, or a run erased.
const History.joins := fn(history: *mut History, at: u64, removed: Slice(*u8), added: String, kind: Kind) -> b8 {
    let count := history.edits.count;
    if count == 0 or kind == .other or history.used + removed.count + added.count > UNDO_BYTES_MAX {
        return false;
    }
    let last := &mut history.edits[count - 1];
    if last.kind != kind {
        return false;
    }
    switch kind {
        case .typed {
            if removed.count > 0 or at != last.at + last.inserted or added.count == 0 {
                return false;
            }
            let is_word_over := last.inserted > 0
                and text.is_space(u32.(added.bytes()[0]))
                and not text.is_space(u32.(history.log[history.used - 1]));
            if is_word_over {
                return false;
            }
            history.write(history.used, added.bytes());
            last.inserted += added.count;
            history.used += added.count;
        }
        case .erased_back {
            if added.count > 0 or last.inserted > 0 or at + removed.count != last.at {
                return false;
            }
            // It eats to the left, so what it took goes in front. The run is the last thing in the log.
            let mut left := last.removed;
            while left > 0 limit iterations UNDO_BYTES_MAX {
                left -= 1;
                history.log[last.offset + removed.count + left] = history.log[last.offset + left];
            }
            history.write(last.offset, removed);
            last.at = at;
            last.removed += removed.count;
            history.used += removed.count;
        }
        case .erased_forward {
            if added.count > 0 or last.inserted > 0 or at != last.at {
                return false;
            }
            history.write(history.used, removed);
            last.removed += removed.count;
            history.used += removed.count;
        }
        case .other {
            return false;
        }
    }
    return true;
};

pub const Way := enum u8 {
    undo;
    redo;
};

/// Takes the last change back or makes it again. A text the program changed since is left alone and forgotten.
pub const Editor.history_step := fn(editor: *mut Editor, target: *mut Target, way: Way) -> b8 {
    let history := &mut editor.history;
    let is_redo := way == .redo;
    if editor.owner == 0 or history.owner != editor.owner {
        return false;
    }
    if history.position == (if is_redo { history.edits.count } else { 0 }) {
        return false;
    }
    let change := history.edits[if is_redo { history.position } else { history.position - 1 }];
    let middle := change.offset + change.removed;
    let removed := history.log[change.offset .. middle];
    let inserted := history.log[middle .. middle + change.inserted];
    let expected := if is_redo { removed } else { inserted };
    let put := text.from_utf8(if is_redo { inserted } else { removed }).or("");

    let words := target.view();
    let range := change.at .. change.at + expected.count;
    let holds := range.end <= words.count
        and words.bytes()[range.start .. range.end] == expected
        and words.count - expected.count + put.count <= target.room();
    if not holds or not target.replace(range, put) {
        history_clear(history);
        return false;
    }
    if is_redo {
        history.position += 1;
        editor.caret_set(change.at + put.count, false);
    } else {
        history.position -= 1;
        editor.caret = change.caret_before;
        editor.anchor = change.anchor_before;
        editor.clamp(target.view());
    }
    return true;
};

// What the keys do.

pub const Outcome := struct {
    has_changed: b8 = false;
    cue: core.Cue = .none;
    is_typing_text: b8 = false;
};

/// On one line: a break of a line, however it is written, and a tab are a space, and every other control character is
/// left out, which a keyboard does not type and a paste can hold.
pub const one_line := fn(words: String) -> String {
    let mut needs: b8 = false;
    for character in words {
        needs = needs or is_break(character) or text.is_control(character.value());
    }
    if not needs {
        return words;
    }
    let mut line := text.Buffer.create(context.temporary);
    let mut is_after_return: b8 = false;
    for character in words {
        let is_second := is_after_return and character == '\n';
        is_after_return = character == '\r';
        let shown: ?char = if is_break(character) {
            if is_second { .none } else { .some(' ') }
        } else if text.is_control(character.value()) {
            .none
        } else {
            .some(character)
        };
        if let .some(kept) := shown and line.write(kept) is .error(_) {
            return "";
        }
    }
    return line.view();
};

const is_break := fn(character: char) -> b8 {
    return switch character {
        case '\n', '\r', '\t', '\u{85}', '\u{2028}', '\u{2029}' { true }
        case _ { false }
    };
};

/// What the pass typed and which editing keys it pressed. `is_visual` walks the line as it is drawn.
pub const Editor.keys_apply := fn(
    editor: *mut Editor,
    target: *mut Target,
    given: *core.Input,
    presses: *core.Presses,
    is_masked: b8,
    is_visual: b8,
) -> Outcome {
    editor.clamp(target.view());
    // A command is no character, whatever the system sent for it.
    let typed := if given.is_commanding() { .{} } else { given.typed };
    let is_typed := typed.count > 0;
    let mut has_letters: b8 = false;
    let mut has_typed: b8 = false;
    for step in typed {
        let before := target.view().count;
        let is_over := editor.caret != editor.anchor;
        switch *step {
            case .letters(letters) {
                let line := one_line(letters);
                if line != "" {
                    editor.selection_replace(target, line, .typed, not is_masked);
                    has_letters = true;
                }
            }
            case .erased(times) {
                for _ in 0 .. times {
                    if editor.caret == 0 and editor.anchor == 0 {
                        break;
                    }
                    editor.erase_back(target, is_masked);
                }
            }
        }
        has_typed = has_typed or is_over or target.view().count != before;
    }
    let typed_count := target.view().count;
    let is_commanded := editor.commands_apply(target, given, presses, is_masked, is_visual);

    let is_erasing := given.has_key(.backspace) or given.has_key(.delete);
    let after := target.view().count;
    let cue: core.Cue = if given.has_key(.enter) or given.has_key(.keypad_enter) {
        .submit
    } else if after > typed_count or (has_letters and has_typed) {
        .type
    } else if after < typed_count or has_typed {
        .erase
    } else if is_typed or (is_erasing and typed_count == 0) {
        .refuse
    } else {
        .none
    };
    return .{ has_changed = has_typed or is_commanded, cue, is_typing_text = has_letters };
};

/// What is selected, or else the character before the caret.
const Editor.erase_back := fn(editor: *mut Editor, target: *mut Target, is_masked: b8) {
    if editor.caret != editor.anchor {
        editor.selection_replace(target, "", .other, not is_masked);
        return;
    }
    let caret := editor.caret;
    let range := previous_of(target.view(), caret) .. caret;
    if range.start < range.end {
        editor.caret_set(editor.replace(target, range, "", .erased_back, not is_masked), false);
    }
};

const Editor.commands_apply := fn(
    editor: *mut Editor,
    target: *mut Target,
    given: *core.Input,
    presses: *core.Presses,
    is_masked: b8,
    is_visual: b8,
) -> b8 {
    let words := target.view();
    let is_shifted := given.is_shifted();
    let is_commanding := given.is_commanding();
    let selection := editor.selection(words.count);
    let is_selecting := selection.start < selection.end;

    if is_commanding {
        if given.has_key(.a) {
            editor.anchor = 0;
            editor.caret = words.count;
            return false;
        }
        if given.has_key(.c) or given.has_key(.x) {
            // A password stays out of the clipboard, where every other program could read it.
            if is_masked or not is_selecting {
                return false;
            }
            let is_copied := given.clipboard_text_set(words[selection.start .. selection.end]);
            if is_copied and given.has_key(.x) {
                editor.selection_replace(target, "", .other, true);
                return true;
            }
            return false;
        }
        if not is_masked and (given.has_key(.y) or given.has_key(.z)) {
            return editor.history_step(target, if given.has_key(.y) or is_shifted { .redo } else { .undo });
        }
        if given.has_key(.v) {
            let pasted := one_line(given.clipboard_text());
            if pasted.count == 0 {
                return false;
            }
            editor.selection_replace(target, pasted, .other, not is_masked);
            return is_selecting or target.view().count != words.count;
        }
    }

    let caret := editor.caret;
    let is_by_word := is_commanding or given.is_alternating();
    // Where the words of a password end would tell where its spaces are.
    let previous := if not is_by_word {
        previous_of(words, caret)
    } else if is_masked {
        0
    } else {
        word_start(words, caret)
    };
    let next := if not is_by_word {
        next_of(words, caret)
    } else if is_masked {
        words.count
    } else {
        word_end(words, caret)
    };

    let mut has_changed: b8 = false;
    let is_back := presses[meta.enum_value(core.Press.backspace)];
    let is_left := presses[meta.enum_value(core.Press.caret_left)];
    if is_back or presses[meta.enum_value(core.Press.delete)] {
        let range := if is_back { previous .. caret } else { caret .. next };
        if is_selecting {
            editor.selection_replace(target, "", .other, not is_masked);
            has_changed = true;
        } else if range.start < range.end {
            let kind: Kind = if is_back { .erased_back } else { .erased_forward };
            editor.caret_set(editor.replace(target, range, "", kind, not is_masked), false);
            has_changed = true;
        }
    } else if is_left or presses[meta.enum_value(core.Press.caret_right)] {
        let logical := if is_left { previous } else { next };
        let is_reordered := is_visual and not is_by_word and not is_masked and bidi.has_right_to_left(words);
        let step := if is_reordered {
            bidi.caret_step(words, caret, if is_left { .left } else { .right })
        } else {
            logical
        };
        // Over a selection it goes to the near edge first.
        let edge := if is_left { selection.start } else { selection.end };
        editor.caret_set(if is_selecting and not is_shifted { edge } else { step }, is_shifted);
    }
    if given.has_key(.home) {
        editor.caret_set(0, is_shifted);
    }
    if given.has_key(.end) {
        editor.caret_set(target.view().count, is_shifted);
    }
    return has_changed;
};

/// The pointer at `offset` of the text: a press puts the caret there, a second one takes the word, and held it selects.
pub const Editor.pointer_apply := fn(
    editor: *mut Editor,
    words: String,
    offset: u64,
    given: *core.Input,
    is_pressed: b8,
    is_held: b8,
    is_masked: b8,
) {
    if is_pressed {
        let is_again := editor.clicked == editor.owner
            and given.now_seconds - editor.click_seconds < DOUBLE_CLICK_SECONDS;
        editor.clicked = editor.owner;
        editor.click_seconds = given.now_seconds;
        editor.is_dragging = true;
        if is_again {
            editor.anchor = if is_masked { 0 } else { word_start(words, offset) };
            editor.caret = if is_masked { words.count } else { word_end(words, offset) };
        } else {
            editor.caret_set(offset, given.is_shifted());
        }
    } else if is_held and editor.is_dragging and given.has_pointer_moved {
        editor.caret_set(offset, true);
    }
};

// Where it is on the line.

/// A text as it is shown: masked, and in the runs it is drawn in where it goes both ways.
pub const Line := struct {
    words: String;
    source: String;
    is_masked: b8;
    runs: ?bidi.Runs = .none;
};

pub const line_of := fn(source: String, is_masked: b8, is_visual: b8) -> Line {
    let words := if is_masked { masked(source) } else { source };
    let is_reordered := is_visual and bidi.has_right_to_left(words);
    return .{ words, source, is_masked, runs = if is_reordered { .some(bidi.runs_of(words)) } else { .none } };
};

/// One star for each character, in `context.temporary`.
const masked := fn(source: String) -> String {
    let mut stars := text.Buffer.create(context.temporary);
    for _ in source {
        if stars.write(MASK) is .error {
            break;
        }
    }
    return stars.view();
};

/// The offset in what is shown of one in the text, and back.
pub const Line.shown_offset := fn(line: *Line, offset: u64) -> u64 {
    if not line.is_masked {
        return offset;
    }
    let mut count: u64 = 0;
    for _ in line.source[..offset] {
        count += MASK.count;
    }
    return count;
};

const Line.source_offset := fn(line: *Line, shown: u64) -> u64 {
    if not line.is_masked {
        return shown;
    }
    let mut at: u64 = 0;
    for _ in 0 .. shown / MASK.count {
        at = next_of(line.source, at);
    }
    return at;
};

pub const Line.width := fn(line: *Line, $advance: fn(words: String, bytes: u64) -> f32) -> f32 {
    return advance(line.words, line.words.count);
};

/// From the start of the line to the caret at `offset` of the text.
pub const Line.caret_x := fn(line: *Line, offset: u64, $advance: fn(words: String, bytes: u64) -> f32) -> f32 {
    let at := line.shown_offset(math.min(offset, line.source.count));
    if let .some(runs) := &line.runs {
        for caret in bidi.carets_of(line.words, runs) {
            if caret.offset == at {
                return line.run_x(runs, caret, advance);
            }
        }
    }
    return advance(line.words, at);
};

const Line.run_x := fn(
    line: *Line,
    runs: *bidi.Runs,
    caret: bidi.Caret,
    $advance: fn(words: String, bytes: u64) -> f32,
) -> f32 {
    let mut left: f32 = 0.0;
    for run in runs[..caret.run] {
        left += advance(line.words[run.offset .. run.end()], run.count);
    }
    let run := &runs[caret.run];
    let words := line.words[run.offset .. run.end()];
    let into := advance(words, caret.offset - run.offset);
    return if run.is_leftward() { left + advance(words, run.count) - into } else { left + into };
};

/// The offset in the text whose caret is nearest to `x`.
pub const Line.offset_at := fn(line: *Line, x: f32, $advance: fn(words: String, bytes: u64) -> f32) -> u64 {
    if let .some(runs) := &line.runs {
        // Widths no longer grow with the offset, so each place is measured.
        let mut best: u64 = 0;
        let mut distance_best := f32.infinity;
        for caret in bidi.carets_of(line.words, runs) {
            let place := line.run_x(runs, caret, advance);
            let distance := math.abs(place - x);
            if distance < distance_best {
                best = caret.offset;
                distance_best = distance;
            }
            // They come from left to right, so the rest is further away.
            if place >= x {
                break;
            }
        }
        return line.source_offset(best);
    }
    if x <= 0.0 {
        return 0;
    }
    // The last boundary at or before it, one measure a step.
    let mut before: u64 = 0;
    let mut last := line.words.count;
    while before < last limit iterations 64 {
        let half := before + (last - before + 1) / 2;
        let middle := if line.words.is_boundary(half) { half } else { next_boundary(line.words, half) };
        if middle <= last and advance(line.words, middle) <= x {
            before = middle;
        } else {
            last = previous_of(line.words, half);
        }
    }
    let after := next_of(line.words, before);
    let is_after := advance(line.words, after) - x < x - advance(line.words, before);
    return line.source_offset(if is_after { after } else { before });
};

const next_boundary := fn(words: String, offset: u64) -> u64 {
    let mut at := offset;
    while at < words.count and not words.is_boundary(at) limit iterations text.CHARACTER_BYTES_MAX {
        at += 1;
    }
    return at;
};

pub const Spans := list.Fixed(f32x2, SPANS_MAX);

/// The start and the end of each piece the selected `range` of the text is drawn in, from left to right.
pub const Line.spans := fn(line: *Line, range: Range(u64), $advance: fn(words: String, bytes: u64) -> f32) -> Spans {
    let from := line.shown_offset(range.start);
    let to := line.shown_offset(range.end);
    let mut spans: Spans = .{};
    let .some(runs) := &line.runs else {
        _ = spans.push(.{ advance(line.words, from), advance(line.words, to) });
        return spans;
    };
    let mut left: f32 = 0.0;
    for run in runs.view() {
        let words := line.words[run.offset .. run.end()];
        let width := advance(words, run.count);
        let first := math.max(from, run.offset);
        let last := math.min(to, run.end());
        if first < last {
            let near := advance(words, first - run.offset);
            let far := advance(words, last - run.offset);
            let start := if run.is_leftward() { left + width - far } else { left + near };
            let end := if run.is_leftward() { left + width - near } else { left + far };
            // One that touches the last goes on from it, and past the bound the last reaches over the rest.
            let count := spans.count;
            let is_touching := count > 0 and math.abs(spans[count - 1].y - start) < 1.0;
            if is_touching or count == SPANS_MAX {
                spans[count - 1].y = end;
            } else {
                _ = spans.push(.{ start, end });
            }
        }
        left += width;
    }
    return spans;
};

/// How far the line is scrolled so that the caret shows and no room is left empty past its end.
pub const scroll_to := fn(scroll: f32, caret_x: f32, width: f32, room: f32) -> f32 {
    // The front of a line can be wider than all of it by the kerning of a pair.
    let whole := math.max(width, caret_x);
    let shown := if caret_x < scroll { caret_x } else { math.max(scroll, caret_x - room) };
    return math.clamp(shown, 0.0 ..= math.max(whole - room, 0.0));
};
