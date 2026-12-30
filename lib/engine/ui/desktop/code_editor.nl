//! Text of many lines on the editing of a field: a code editor with line numbers and colours, a text area for prose in a
//! form, and a bar over either that finds and replaces.
//!
//! ```nya
//! let mut source := text.Buffer.create(memory);
//! let mut view: code_editor.TextView = .{ language = .lua, has_line_band = true };
//! let mut find := code_editor.Find.create(memory);
//!
//! interface.find_bar("find", &mut find, &mut source, &mut view);
//! if interface.code_editor("source", &mut source, &mut view) {
//!     recompile(source.view());
//! }
//! ```
//!
//! A newline is a byte like any other: enter inserts one and backspace at the start of a line takes the one before it,
//! so every edit is a field's edit and the undo history is the fields' too. The caret and the selection belong to the
//! one keyboard the interface has and not to the view. A view walks rows: a code editor's are its lines, a text area
//! cuts its lines after the last space that fits. They are found anew in every pass and after every edit and lie in the
//! temporary arena, so a view holds nothing that could be stale.
scope code_editor;

const arena := scope "std/arena";
const bidi := scope "std/text/bidi";
const code_syntax := scope "engine/ui/desktop/code_syntax";
const convert := scope "std/convert";
const edit := scope "engine/ui/edit";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const storage := scope "std/memory";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ Color } := scope "std/color";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// The most that typing makes of a text. A longer one is shown whole and may be edited, and does not grow.
pub const TEXT_BYTES_MAX: u64 = 65535;

/// Of what a find bar looks for, and of what it puts there.
pub const QUERY_BYTES_MAX: u64 = 255;

pub const TAB_WIDTH: u64 = 4;
pub const TAB_WIDTH_MAX: u64 = 16;
pub const AREA_ROWS: u64 = 4;

/// The gutter has room for so many, so it does not jump at the tenth line.
const NUMBER_DIGITS_MIN: u64 = 2;

/// What a code editor asks for where nothing sizes it, in letters and lines.
const NATURAL_COLUMNS: f32 = 40.0;
const NATURAL_LINES_MAX: u64 = 12;
/// The least a text area is wide, in line heights.
const AREA_WIDTH_LINES: f32 = 12.0;

/// How much of a line is measured first to find where it breaks, twice as much while all of it fits. Some rows of
/// prose, so most rows take one measure and a long line is not measured whole for each of its rows.
const WRAP_WINDOW_BYTES: u64 = 256;

/// Of the selection's colour, so the three read apart where they meet.
const BAND_SHARE: f32 = 0.4;
const MATCH_SHARE: f32 = 0.6;

/// In letters.
const CARET_WIDTH: f32 = 0.1;
const UNDERLINE_HEIGHT: f32 = 0.2;

/// A match out of sight lands this far down the view, so what leads to it shows too.
const REVEAL_SHARE: f32 = 1.0 / 3.0;

const NUMBER_BYTES: u64 = 0;
const NUMBER_LINES: u64 = 1;
const NUMBER_FIRST_ROW: u64 = 2;
const NUMBER_ROWS_IN_SIGHT: u64 = 3;
const NUMBER_CARET_LINE: u64 = 4;
const NUMBER_SELECTED: u64 = 5;

/// A view while it is on screen. Its text is never listed, only how much there is.
const TEXT_VIEW: live.Kind = .{
    name = "ui text view",
    states = .{ "reading", "typing" },
    numbers = .{
        .{ name = "bytes", unit = .bytes },
        .{ name = "lines" },
        .{ name = "first row" },
        .{ name = "rows in sight" },
        .{ name = "caret line" },
        .{ name = "selected", unit = .bytes },
    },
};

/// What the caller keeps of a view from pass to pass, the settings first. It has no pointers, so it survives a hot
/// reload.
pub const TextView := struct {
    /// Pixels the text is moved left and up by. A view keeps the caret in sight.
    scroll: f32x2 = .{ 0.0, 0.0 };
    /// The spaces that stand for a tab, so no column depends on where tabs stop.
    tab_width: u64 = TAB_WIDTH;
    /// A faint band behind the line of the caret.
    has_line_band: b8 = false;
    language: code_syntax.Language = .plain;
    /// What is pasted or typed past them is left out, in whole characters.
    bytes_max: u64 = TEXT_BYTES_MAX;
    /// Bytes drawn as found. A find bar writes them.
    match: Range(u64) = 0 .. 0;

    // What the last pass found. Writing them changes nothing.

    /// `.none` while the view has not the keyboard.
    cursor: ?Cursor = .none;
    is_changed: b8 = false;
    /// Control and F were pressed in it. A find bar reads it and opens.
    is_find_asked: b8 = false;
    lines: u64 = 0;
    /// The first row in sight and how many are, a text area's rows being pieces of its lines.
    first_row: u64 = 0;
    visible_rows: u64 = 0;

    memory: Memory = .{};
};

/// Both from 0. The column counts characters and not bytes.
pub const Cursor := struct {
    line: u64;
    column: u64;
};

/// What a `TextView` keeps for itself.
@opaque
pub const Memory := struct {
    /// The widget's, by which a find bar puts its edits into the view's history.
    id: u64 = 0;
    /// Where a run of up and down started, from the start of the row, so short rows on the way do not pull it in.
    goal_x: ?f32 = .none;
    /// The next pass brings the match into sight.
    is_reveal_asked: b8 = false;
    is_selecting: b8 = false;
    click: ?Click = .none;
    syntax: SyntaxMemory = .{};
    rows: RowsKept = .{};
    is_refusal_logged: b8 = false;
    is_length_logged: b8 = false;
};

const Click := struct {
    seconds: f64;
    point: f32x2;
};

/// What the text before byte `upto` leaves open, and the hash of that text, so a view at rest does not scan it again.
/// The hash of a point runs on from the point before, so that one pass over the bytes proves every point it passes.
const SyntaxPoint := struct {
    upto: u64 = 0;
    state: code_syntax.State = .closed;
    hash: u64 = 0;
};

/// A point every `SYNTAX_POINT_LINES` lines, so a view that moves up or down starts again from the nearest one before
/// it and an edit loses only the points after it.
const SYNTAX_POINTS_MAX: u64 = 64;
const SYNTAX_POINT_LINES: u64 = 64;

const SyntaxMemory := struct {
    language: code_syntax.Language = .plain;
    points: SyntaxPoint[SYNTAX_POINTS_MAX] = .{};
    count: u64 = 0;
    /// The last answer and how many points stood before it, so a view at rest has nothing to scan.
    answer: SyntaxPoint = .{};
    answer_after: u64 = 0;
    has_answer: b8 = false;
};

pub const TextArea := struct {
    /// Shown dim while the text is empty and not typed into.
    placeholder: String = "";
    rows: u64 = AREA_ROWS;
};

/// Where a view stands in this pass and what it is.
const Page := struct {
    id: u64;
    role: ui.TextRole;
    /// Of a code editor, which has a tab key and a gutter and scrolls across where a text area wraps.
    is_code: b8;
    bounds: Rect;
    /// `bounds` without the gutter.
    area: Rect;
    /// Where the first letter stands before anything scrolls.
    origin: f32x2;
    /// What is seen of a row and of all rows.
    room: f32x2;
    line: f32;
    cell: f32;
    placeholder: String = "";
};

/// The byte each row starts at.
const Rows := list.DynamicArray(u32);

/// The most rows of a wrapped view that are kept from one pass to the next.
const ROWS_KEPT_MAX: u64 = 2048;

/// What a wrapped view's rows were found for: the text, the width it was cut to and the face it was measured in. While
/// none of them changed, the rows are the same and need no measuring. The face is told by the width of a sample, since
/// the interface has no number for it.
const RowsKept := struct {
    is_made: b8 = false;
    hash: u64 = 0;
    bytes: u64 = 0;
    room: f32 = 0.0;
    role: ui.TextRole = .inherit;
    sample: f32 = 0.0;
    count: u64 = 0;
    starts: u32[ROWS_KEPT_MAX] = .{};
};

const FACE_SAMPLE := "Wmi0 ,j";

// The bytes.

/// A letter, a digit, an underscore or any byte of a character beyond ASCII.
const is_word_byte := fn(byte: u8) -> b8 {
    return text.is_letter_or_digit(byte) or byte == '_' or byte >= 0x80;
};

/// The word that `offset` stands in or beside, empty where it touches none.
const word_around := fn(content: String, offset: u64) -> Range(u64) {
    let bytes := content.bytes();
    let mut start := offset;
    let mut end := offset;
    while start > 0 and is_word_byte(bytes[start - 1]) limit iterations bytes.count {
        start -= 1;
    }
    while end < bytes.count and is_word_byte(bytes[end]) limit iterations bytes.count {
        end += 1;
    }
    return start .. end;
};

const line_start := fn(content: String, offset: u64) -> u64 {
    let bytes := content.bytes();
    let mut start := offset;
    while start > 0 and bytes[start - 1] != '\n' limit iterations bytes.count {
        start -= 1;
    }
    return start;
};

/// The newline that ends the line of `offset`, or the end of the text.
const line_end := fn(content: String, offset: u64) -> u64 {
    return text.find_with(content, "\n", .{ from = offset }).or(content.count);
};

/// How many digits `value` has in base 10, 1 for 0.
const digits_count := fn(value: u64) -> u64 {
    let mut digits: u64 = 1;
    let mut rest := value / 10;
    while rest > 0 limit iterations 20 {
        digits += 1;
        rest /= 10;
    }
    return digits;
};

const lines_count := fn(content: String) -> u64 {
    return text.count_of(content, "\n") + 1;
};

const cursor_at := fn(content: String, offset: u64) -> Cursor {
    let before := content[..offset];
    let mut column: u64 = 0;
    for _ in content[line_start(content, offset) .. offset] {
        column += 1;
    }
    return .{ line = text.count_of(before, "\n"), column };
};

/// `cursor_at` for a view whose rows are known: in a code editor they are the lines, so the line is the row and the text
/// before it is not counted again.
const cursor_in := fn(page: *Page, rows: Slice(*u32), content: String, offset: u64) -> Cursor {
    if not page.is_code {
        return cursor_at(content, offset);
    }
    let line := row_of(rows, offset);
    let mut column: u64 = 0;
    for _ in content[u64.(rows[line]) .. offset] {
        column += 1;
    }
    return .{ line, column };
};

/// `offset` in a text the caller may have changed since: not past its end and not inside a character.
const offset_valid := fn(content: String, offset: u64) -> u64 {
    return text.truncate(content, offset).count;
};

/// Text from outside with its carriage returns left out, `\r\n` being one end of a line.
const returns_drop := fn(memory: *mut arena.Arena, value: String) -> Result(String, arena.OutOfMemory) {
    if not text.contains(value, "\r") {
        return value;
    }
    return text.replace(memory, value, "\r", "");
};

// Rows.

/// Bytes of row `index`, without the newline that ends it.
const row_range := fn(rows: Slice(*u32), content: String, index: u64) -> Range(u64) {
    let start := u64.(rows[index]);
    let next := if index + 1 < rows.count { u64.(rows[index + 1]) } else { content.count };
    let has_newline := next > start and content.bytes()[next - 1] == '\n';
    let end := if has_newline { next - 1 } else { next };
    return start .. end;
};

/// The last row that starts at or before `offset`, so a caret at a wrap stands at the start of the row after it.
const row_of := fn(rows: Slice(*u32), offset: u64) -> u64
requires rows.count > 0
{
    let mut low: u64 = 0;
    let mut high := rows.count - 1;
    while low < high limit iterations 64 {
        let middle := low + (high - low + 1) / 2;
        if u64.(rows[middle]) <= offset {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    return low;
};

/// How far a caret goes on a row: to the end of the line, or before the last character where the line goes on, since its
/// end is there the start of the next row.
const row_last := fn(content: String, row: Range(u64)) -> u64 {
    let ends_line := row.end == content.count or content.bytes()[row.end] == '\n';
    if ends_line or row.end == row.start {
        return row.end;
    }
    return math.max(edit.previous_of(content, row.end), row.start);
};

/// How wide `piece` is, on its own and whatever it holds: in code `##` separates no id from a label.
const width_of := fn(interface: *mut Interface($State, $presenter), role: ui.TextRole, piece: String) -> f32 {
    return if piece == "" { 0.0 } else { interface.text_advance(role, piece, piece.count) };
};

/// Where the row from `start` in the line that ends at `end` breaks to fit `room`: after the last space that fits, else
/// inside the word, and at `end` when the rest fits.
const wrap_at := fn(
    interface: *mut Interface($State, $presenter),
    role: ui.TextRole,
    content: String,
    start: u64,
    end: u64,
    room: f32,
) -> u64
requires start < end
{
    let rest := content[start .. end];
    let mut fitting: u64 = 0;
    let mut window := WRAP_WINDOW_BYTES;
    while true limit iterations 64 {
        let seen := text.truncate(rest, window);
        fitting = interface.text_fit(role, seen, room);
        if fitting < seen.count {
            break;
        }
        if seen.count == rest.count {
            return end;
        }
        window *= 2;
    }

    // At least one character, also where the box is narrower than that, so the rows always advance.
    if fitting == 0 {
        return edit.next_of(content, start);
    }
    let bytes := content.bytes();
    let mut cut := start + fitting;
    if bytes[cut] == ' ' {
        // Spaces after the last word that fits stay on its row, so the next one starts with a letter.
        while cut < end and bytes[cut] == ' ' limit iterations bytes.count {
            cut += 1;
        }
        return cut;
    }
    while cut > start and bytes[cut - 1] != ' ' limit iterations bytes.count {
        cut -= 1;
    }
    return if cut > start { cut } else { start + fitting };
};

const rows_find := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    content: String,
    rows: *mut Rows,
) -> Result(void, arena.OutOfMemory) {
    rows.clear();
    // Room for all of them at once, so the list does not grow in steps: a row for each line and, in a text area, for each
    // time the room is used up.
    let lines := lines_count(content);
    let columns := math.max(convert.saturate(u64, math.floor(page.room.x / page.cell)), 1);
    let wrapped := if page.is_code { 0 } else { content.count / columns };
    rows.reserve(math.min(lines + wrapped, content.count + 1))!;
    let mut start: u64 = 0;
    while true limit iterations content.count + 1 {
        let end := line_end(content, start);
        rows.push(convert.exact(u32, start))!;
        if not page.is_code {
            let mut at := start;
            while at < end limit iterations end - start {
                at = wrap_at(interface, page.role, content, at, end, page.room.x);
                if at < end {
                    rows.push(convert.exact(u32, at))!;
                }
            }
        }
        if end == content.count {
            break;
        }
        start = end + 1;
    }
};

/// `rows_find`, except that a wrapped view whose text, width and face are what its last rows were found for takes them
/// from there, which is every pass but the one after an edit, and every call but the first after it.
const rows_find_kept := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    content: String,
    rows: *mut Rows,
    kept: *mut RowsKept,
) -> Result(void, arena.OutOfMemory) {
    if page.is_code {
        return rows_find(interface, page, content, rows);
    }
    let text_hash := hash.wyhash(content.bytes());
    let sample := width_of(interface, page.role, FACE_SAMPLE);
    let is_same := kept.is_made
        and kept.hash == text_hash
        and kept.bytes == content.count
        and kept.room == page.room.x
        and kept.role == page.role
        and kept.sample == sample;
    if is_same {
        rows.clear();
        rows.append(kept.starts[..kept.count])!;
        return;
    }
    rows_find(interface, page, content, rows)!;
    kept.is_made = rows.items.count <= ROWS_KEPT_MAX;
    if not kept.is_made {
        return;
    }
    storage.copy(kept.starts[..rows.items.count], rows.items);
    kept.count = rows.items.count;
    kept.hash = text_hash;
    kept.bytes = content.count;
    kept.room = page.room.x;
    kept.role = page.role;
    kept.sample = sample;
};

/// Where the caret at `offset` stands, from the start of its row.
const caret_x := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    content: String,
    row: Range(u64),
    offset: u64,
) -> f32 {
    let line := interface.line(content[row.start .. row.end]);
    return interface.line_caret_x(page.role, &line, offset - row.start);
};

/// The place for a caret on row `index` nearest `x` from the row's start.
const offset_on_row := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    content: String,
    rows: Slice(*u32),
    index: u64,
    x: f32,
) -> u64 {
    let row := row_range(rows, content, index);
    let line := interface.line(content[row.start .. row.end]);
    let nearest := row.start + interface.line_offset_at(page.role, &line, x);
    return math.min(nearest, row_last(content, row));
};

/// The place for a caret nearest `point`, on the first or the last row where it lies above or below them.
const offset_at := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *TextView,
    content: String,
    rows: Slice(*u32),
    point: f32x2,
) -> u64 {
    let down := math.floor((point.y - page.origin.y + view.scroll.y) / page.line);
    let index := math.min(convert.saturate(u64, down), rows.count - 1);
    let x := interface.mirror_keep_x(point.x, page.area) - page.origin.x + view.scroll.x;
    return offset_on_row(interface, page, content, rows, index, x);
};

// Editing.

const selection_of := fn(editor: *edit.Editor) -> Range(u64) {
    return math.min(editor.caret, editor.anchor) .. math.max(editor.caret, editor.anchor);
};

/// A text that is longer than its view lets it grow may keep its length, so that what is selected can be written over.
const bytes_limit := fn(source: *text.Buffer, view: *TextView) -> u64 {
    return math.max(view.bytes_max, source.view().count);
};

/// Puts `value` in the place of `range`, as one step of the view's history or as part of the last one of its kind.
const range_replace := fn(
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
    range: Range(u64),
    value: String,
    kind: edit.Kind,
) -> b8 {
    let editor := &mut interface.state.editor;
    let count_before := source.view().count;
    let mut target := edit.target_of(source, bytes_limit(source, view));
    let caret := editor.replace(&mut target, range, value, kind, true);
    editor.caret_set(caret, false);
    view.memory.goal_x = .none;
    let is_changed := range.end > range.start or source.view().count != count_before;
    view.is_changed = view.is_changed or is_changed;
    return is_changed;
};

/// Erases what is selected, or else the character or the word before the caret or after it.
const erase_run := fn(
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
    is_back: b8,
    is_by_word: b8,
) -> b8 {
    let content := source.view();
    let editor := &interface.state.editor;
    let caret := editor.caret;
    let mut range := selection_of(editor);
    let mut kind: edit.Kind = .other;
    if range.end == range.start and is_back {
        let start := if is_by_word { edit.word_start(content, caret) } else { edit.previous_of(content, caret) };
        range = start .. caret;
        kind = .erased_back;
    } else if range.end == range.start {
        let end := if is_by_word { edit.word_end(content, caret) } else { edit.next_of(content, caret) };
        range = caret .. end;
        kind = .erased_forward;
    }
    view.memory.goal_x = .none;
    return range.end > range.start and range_replace(interface, source, view, range, "", kind);
};

/// What the keys did. An edit moves every row after it, and a move has the view follow the caret.
const Outcome := struct {
    is_edited: b8 = false;
    is_moved: b8 = false;
};

const copy_run := fn(
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
    is_cut: b8,
) -> Outcome {
    let range := selection_of(&interface.state.editor);
    if range.end == range.start {
        return .{};
    }
    // Nothing is cut that the clipboard has not.
    if not interface.clipboard_text_set(source.view()[range.start .. range.end]) {
        log.warn("the clipboard refused a selection", .{ bytes = range.end - range.start });
        return .{};
    }
    if not is_cut {
        return .{};
    }
    let is_edited := range_replace(interface, source, view, range, "", .other);
    return .{ is_edited, is_moved = is_edited };
};

const paste_run := fn(
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
) -> Result(Outcome, arena.OutOfMemory) {
    // Empty also on a terminal, which answers later and as typed text.
    let value := returns_drop(context.temporary, interface.clipboard_text())!;
    if value == "" {
        return .{};
    }
    let range := selection_of(&interface.state.editor);
    let kept := source.view().count - (range.end - range.start);
    let is_edited := range_replace(interface, source, view, range, value, .other);
    if source.view().count < kept + value.count {
        log.warn(
            "a pasted text was cut to the room its view has",
            .{ bytes = value.count, inserted = source.view().count - kept, bytes_max = view.bytes_max },
        );
    }
    return .{ is_edited, is_moved = is_edited };
};

/// The shortcuts made with the command key, `.none` where none was pressed and the key may mean something else.
const command_run := fn(
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
) -> Result(?Outcome, arena.OutOfMemory) {
    let given := &interface.state.given;
    let editor := &mut interface.state.editor;
    let is_shifted := given.is_shifted();

    if given.has_key(.a) {
        editor.anchor = 0;
        editor.caret = source.view().count;
        view.memory.goal_x = .none;
        // The view stays where it is, a person who takes all looks for nothing.
        return .some(.{});
    }
    if given.has_key(.f) {
        view.is_find_asked = true;
        return .some(.{});
    }
    if given.has_key(.c) or given.has_key(.x) {
        return .some(copy_run(interface, source, view, given.has_key(.x)));
    }
    if given.has_key(.v) {
        return .some(paste_run(interface, source, view)!);
    }

    let is_redo := given.has_key(.y) or (given.has_key(.z) and is_shifted);
    let is_undo := given.has_key(.z) and not is_shifted;
    if not is_undo and not is_redo {
        return .none;
    }
    let mut target := edit.target_of(source, bytes_limit(source, view));
    let is_edited := editor.history_step(&mut target, if is_redo { .redo } else { .undo });
    if is_edited {
        view.is_changed = true;
        view.memory.goal_x = .none;
    }
    return .some(.{ is_edited, is_moved = is_edited });
};

/// Where left or right goes on a row whose text runs both ways: along the letters as they are drawn, and past the row's
/// edge the way it is read. `.none` for a row in one direction, whose letters are drawn as they are stored.
const visual_step := fn(
    interface: *mut Interface($State, $presenter),
    content: String,
    rows: Slice(*u32),
    is_leftward: b8,
) -> ?u64 {
    let caret := interface.state.editor.caret;
    let index := row_of(rows, caret);
    let row := row_range(rows, content, index);
    let line := content[row.start .. row.end];
    if not bidi.has_right_to_left(line) {
        return .none;
    }
    let step := row.start + bidi.caret_step(line, caret - row.start, if is_leftward { .left } else { .right });
    if step != caret {
        return .some(step);
    }
    let is_forward := is_leftward == bidi.is_paragraph_leftward(line);
    if is_forward and index + 1 < rows.count {
        return .some(u64.(rows[index + 1]));
    }
    if not is_forward and index > 0 {
        return .some(row_last(content, row_range(rows, content, index - 1)));
    }
    return .some(caret);
};

/// The keys that move the caret. True where one was pressed.
const moves_run := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *mut TextView,
    content: String,
    rows: Slice(*u32),
    is_command: b8,
) -> b8 {
    let state := &mut interface.state;
    let given := &state.given;
    let editor := &mut state.editor;
    let is_shifted := given.is_shifted();
    let mut is_moved := false;

    let is_leftward := state.has_press(.caret_left);
    if is_leftward or state.has_press(.caret_right) {
        let selection := selection_of(editor);
        let logical := if is_leftward and is_command {
            edit.word_start(content, editor.caret)
        } else if is_leftward {
            edit.previous_of(content, editor.caret)
        } else if is_command {
            edit.word_end(content, editor.caret)
        } else {
            edit.next_of(content, editor.caret)
        };
        let step := if is_command {
            logical
        } else {
            visual_step(interface, content, rows, is_leftward).or(logical)
        };
        // Without shift a selection collapses to the end the key points to.
        let edge := if is_leftward { selection.start } else { selection.end };
        let is_collapsing := selection.end > selection.start and not is_shifted;
        editor.caret_set(if is_collapsing { edge } else { step }, is_shifted);
        view.memory.goal_x = .none;
        is_moved = true;
    }

    let is_up := state.has_press(.caret_up);
    if is_up or state.has_press(.caret_down) {
        let index := row_of(rows, editor.caret);
        let row := row_range(rows, content, index);
        let goal := view.memory.goal_x.or(caret_x(interface, page, content, row, editor.caret));
        view.memory.goal_x = .some(goal);
        let target := if is_up and index == 0 {
            0
        } else if not is_up and index + 1 == rows.count {
            content.count
        } else {
            offset_on_row(interface, page, content, rows, if is_up { index - 1 } else { index + 1 }, goal)
        };
        editor.caret_set(target, is_shifted);
        is_moved = true;
    }

    // The ends of the row and not of the text.
    let is_home := given.has_key(.home);
    if is_home or given.has_key(.end) {
        let row := row_range(rows, content, row_of(rows, editor.caret));
        editor.caret_set(if is_home { row.start } else { row_last(content, row) }, is_shifted);
        view.memory.goal_x = .none;
        is_moved = true;
    }
    return is_moved;
};

/// Takes up to `width` spaces from the start of the caret's line.
const outdent_run := fn(
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
    width: u64,
) -> b8 {
    let content := source.view();
    let caret := interface.state.editor.caret;
    let start := line_start(content, caret);
    let mut end := start;
    while end < content.count and end < start + width and content.bytes()[end] == ' ' limit iterations TAB_WIDTH_MAX {
        end += 1;
    }
    if end == start or not range_replace(interface, source, view, start .. end, "", .other) {
        return false;
    }
    interface.state.editor.caret_set(math.max(caret, end) - (end - start), false);
    return true;
};

/// Every key that is no letter.
const keys_run := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    source: *mut text.Buffer,
    view: *mut TextView,
    rows: Slice(*u32),
    is_command: b8,
) -> Result(Outcome, arena.OutOfMemory) {
    let state := &mut interface.state;
    let editor := &mut state.editor;
    let selection := selection_of(editor);

    if is_command {
        if let .some(outcome) := command_run(interface, source, view)! {
            return outcome;
        }
    }

    let is_back := state.has_press(.backspace);
    if is_back or state.has_press(.delete) {
        let is_edited := erase_run(interface, source, view, is_back, is_command);
        return .{ is_edited, is_moved = is_edited };
    }

    // Both are typed text, so a newline ends the undo step of a word as a space does.
    let is_enter := state.given.has_key(.enter) or state.given.has_key(.keypad_enter);
    let is_tab := page.is_code and state.has_press(.tab);
    if is_tab {
        // Spent on the text, or the focus would go on to the next widget. Escape is the way out of code.
        state.presses[meta.enum_value(ui.Press.tab)] = false;
    }
    let width := math.clamp(view.tab_width, 1 ..= TAB_WIDTH_MAX);
    if is_tab and state.given.is_shifted() {
        let is_edited := outdent_run(interface, source, view, width);
        return .{ is_edited, is_moved = is_edited };
    }
    if is_enter or is_tab {
        let value := if is_enter { "\n" } else { "                "[..width] };
        let is_edited := range_replace(interface, source, view, selection, value, .typed);
        return .{ is_edited, is_moved = is_edited };
    }

    let is_moved := moves_run(interface, page, view, source.view(), rows, is_command);
    return .{ is_moved };
};

/// A press sets the caret and a drag selects from there; a second press on the same spot takes the word. True where the
/// caret moved.
const pointer_run := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *mut TextView,
    content: String,
    rows: Slice(*u32),
) -> b8 {
    let state := &mut interface.state;
    let given := &state.given;
    let editor := &mut state.editor;

    if let .some(point) := interface.pointer() and given.is_pointer_pressed and page.area.contains(point) {
        let offset := offset_at(interface, page, view, content, rows, point);
        let is_second := if let .some(last) := view.memory.click {
            given.now_seconds - last.seconds < edit.DOUBLE_CLICK_SECONDS
                and math.abs(point.x - last.point.x) <= page.cell
                and math.abs(point.y - last.point.y) <= page.cell
        } else {
            false
        };
        view.memory.click = .some(.{ seconds = given.now_seconds, point });
        view.memory.is_selecting = true;
        view.memory.goal_x = .none;
        if is_second {
            let word := word_around(content, offset);
            editor.anchor = word.start;
            editor.caret = word.end;
        } else {
            editor.caret_set(offset, given.is_shifted());
        }
        return true;
    }

    // The drag belongs to the press that began it, wherever the pointer goes.
    if not given.is_pointer_down {
        view.memory.is_selecting = false;
    }
    if view.memory.is_selecting and given.has_pointer_moved and let .some(point) := state.pointer {
        editor.caret_set(offset_at(interface, page, view, content, rows, point), true);
        return true;
    }
    return false;
};

/// The input of a view that has the keyboard. True where the caret moved, and the view is to follow it.
const typing_run := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    widget: *present.WidgetState,
    source: *mut text.Buffer,
    view: *mut TextView,
    rows: *mut Rows,
) -> Result(b8, arena.OutOfMemory) {
    let state := &mut interface.state;
    let given := &state.given;
    let editor := &mut state.editor;

    // In every pass, or the keyboard is taken for given up.
    state.typing_start(page.id, page.area, .multiline);
    if widget.is_activated {
        // A tap brings back an on-screen keyboard that the person put away.
        interface.is_typing_tapped = true;
    }
    editor.caret = offset_valid(source.view(), editor.caret);
    editor.anchor = offset_valid(source.view(), editor.anchor);

    // Some systems report the key that writes `@` or `{` as control and alt together, which is no command.
    let is_command := given.is_commanding() and not given.is_alternating();
    let mut is_moved := false;
    let mut is_typed := false;
    let steps := if is_command { .{} } else { given.typed };
    for step in steps {
        switch *step {
            case .letters(letters): {
                let typed := returns_drop(context.temporary, letters)!;
                is_typed = range_replace(interface, source, view, selection_of(editor), typed, .typed) or is_typed;
            };
            case .erased(times): {
                for _ in 0 .. times {
                    if not erase_run(interface, source, view, true, false) {
                        break;
                    }
                    is_typed = true;
                }
            };
        }
        is_moved = true;
    }
    if is_typed {
        rows_find_kept(interface, page, source.view(), rows, &mut view.memory.rows)!;
    }

    let outcome := keys_run(interface, page, source, view, rows.items, is_command)!;
    if outcome.is_edited {
        rows_find_kept(interface, page, source.view(), rows, &mut view.memory.rows)!;
    }
    // Enter does not end the typing, as it does in a field: it is a character here.
    let is_inside := if let .some(point) := interface.pointer() { page.bounds.contains(point) } else { false };
    let is_left := state.is_typing_dismissed
        or state.typing_waiting is .some(_)
        or (given.is_pointer_pressed and not is_inside);
    let is_pressed := given.is_pointer_pressed and page.area.contains(interface.pointer().or(.{ -1.0, -1.0 }));
    // Kept before the press is measured, which was made on rows that show it.
    if (is_pressed or is_left) and composition_keep(interface, source, view)! {
        rows_find_kept(interface, page, source.view(), rows, &mut view.memory.rows)!;
    }
    let is_pointed := pointer_run(interface, page, view, source.view(), rows.items);
    if state.is_cancelling_typing or is_left or state.has_press(.tab) {
        state.typing_stop();
        view.memory.is_selecting = false;
    }
    return is_moved or outcome.is_moved or is_pointed;
};

/// Ends what an input method has open and leaves its letters in the text. False where there were none.
const composition_keep := fn(
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
) -> Result(b8, arena.OutOfMemory) {
    let composing := interface.state.given.composing.text;
    if composing.count == 0 {
        return false;
    }
    let composed := returns_drop(context.temporary, composing)!;
    let _ := range_replace(interface, source, view, selection_of(&interface.state.editor), composed, .typed);
    interface.composition_land();
    return true;
};

/// Takes the keyboard. A click puts the caret where it was made, a key at the end, ready to go on writing. False where
/// another field has yet to give it back.
const typing_begin := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *mut TextView,
    content: String,
    rows: Slice(*u32),
) -> b8 {
    let state := &mut interface.state;
    let is_clicked := state.given.is_pointer_released
        or (if let .some(waiting) := state.typing_waited(page.id) { waiting.is_clicked } else { false });
    state.focus_tabbed = 0;
    if not state.typing_ask(page.id, is_clicked) {
        return false;
    }
    let mut caret := content.count;
    if is_clicked and let .some(point) := interface.pointer() and page.area.contains(point) {
        caret = offset_at(interface, page, view, content, rows, point);
    }
    state.typing_start(page.id, page.area, .multiline);
    state.editor.caret_set(caret, false);
    view.memory.goal_x = .none;
    return true;
};

// Scrolling.

/// The wheel, unless the view stands already at the end it turns to: then the page around it scrolls, and a text that
/// fits its box never holds a page up.
const wheel_run := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *mut TextView,
    scroll_max: f32,
) {
    let state := &mut interface.state;
    let .some(point) := interface.pointer() else {
        return;
    };
    if not page.bounds.contains(point) {
        return;
    }
    let step := interface.look().scroll_step;
    let turn := state.wheel;
    if (turn.y > 0.0 and view.scroll.y > 0.0) or (turn.y < 0.0 and view.scroll.y < scroll_max) {
        view.scroll.y -= turn.y * step;
        state.wheel.y = 0.0;
    }
    if turn.x != 0.0 and page.is_code {
        view.scroll.x -= turn.x * step;
        state.wheel.x = 0.0;
    }
};

const match_reveal := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *mut TextView,
    content: String,
    rows: Slice(*u32),
) {
    let index := row_of(rows, view.match.start);
    let top := convert.round_nearest(f32, index) * page.line;
    let x := caret_x(interface, page, content, row_range(rows, content, index), view.match.start);
    if top < view.scroll.y or top + page.line > view.scroll.y + page.room.y {
        view.scroll.y = top - math.floor(page.room.y * REVEAL_SHARE);
    }
    if x < view.scroll.x or x > view.scroll.x + page.room.x {
        view.scroll.x = x - page.room.x * 0.5;
    }
};

/// Moves the view as little as shows the caret.
const caret_follow := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *mut TextView,
    content: String,
    rows: Slice(*u32),
    caret: u64,
) {
    let index := row_of(rows, caret);
    let top := convert.round_nearest(f32, index) * page.line;
    let x := caret_x(interface, page, content, row_range(rows, content, index), caret);
    view.scroll.y = math.max(math.min(view.scroll.y, top), top + page.line - page.room.y);
    view.scroll.x = math.max(math.min(view.scroll.x, x), x - page.room.x);
};

// Colours.

/// What the lines before `upto`, the start of one, leave open. A hash runs at the speed of memory and the scan does not,
/// so the text above the view is hashed in every pass and scanned only from the last point that still holds: the one
/// the view moved away from, or the last before an edit.
const syntax_state_at := fn(view: *mut TextView, content: String, upto: u64) -> code_syntax.State {
    let memory := &mut view.memory.syntax;
    let bytes := content.bytes();
    if memory.language != view.language {
        *memory = .{ language = view.language };
    }

    // The points up to `upto` that the text still has, each proved by the bytes since the one before.
    let mut valid: u64 = 0;
    let mut start: SyntaxPoint = .{};
    while valid < memory.count limit iterations SYNTAX_POINTS_MAX {
        let point := memory.points[valid];
        if point.upto > upto or point.upto > bytes.count {
            break;
        }
        if hash.wyhash(bytes[start.upto .. point.upto], start.hash) != point.hash {
            memory.count = valid;
            break;
        }
        start = point;
        valid += 1;
    }
    if start.upto == upto {
        return start.state;
    }
    let is_at_rest := memory.has_answer and memory.answer_after == valid and memory.answer.upto == upto;
    if is_at_rest and hash.wyhash(bytes[start.upto .. upto], start.hash) == memory.answer.hash {
        return memory.answer.state;
    }

    // What follows is scanned again, so the points behind it are made anew on the way.
    memory.count = valid;
    let mut state := start.state;
    let mut at := start.upto;
    let mut segment_start := start.upto;
    let mut segment_hash := start.hash;
    let mut lines: u64 = 0;
    while at < upto limit iterations bytes.count {
        let end := line_end(content, at);
        code_syntax.highlight(view.language, content[at .. end], &mut state);
        at = end + 1;
        lines += 1;
        if lines == SYNTAX_POINT_LINES and at < upto and memory.count < SYNTAX_POINTS_MAX {
            segment_hash = hash.wyhash(bytes[segment_start .. at], segment_hash);
            segment_start = at;
            memory.points[memory.count] = .{ upto = at, state, hash = segment_hash };
            memory.count += 1;
            lines = 0;
        }
    }
    memory.answer = .{ upto, state, hash = hash.wyhash(bytes[segment_start .. upto], segment_hash) };
    memory.answer_after = memory.count;
    memory.has_answer = true;
    return state;
};

const token_color := fn(style: *ui.Style, token: code_syntax.Token) -> Color {
    return switch token {
        case .text: { style.text.normal };
        case .keyword: { style.syntax.keyword };
        case .type: { style.syntax.type };
        case .constant: { style.syntax.constant };
        case .number: { style.syntax.number };
        case .string: { style.syntax.string };
        case .comment: { style.syntax.comment };
        case .directive: { style.syntax.directive };
    };
};

// Drawing.

/// What is drawn: the text, and at the caret what an input method has open, for which the letters after it make room.
const Shown := struct {
    content: String;
    rows: Slice(*u32);
    match: Range(u64) = 0 .. 0;
    /// Both `.none` while the view has not the keyboard.
    caret: ?u64 = .none;
    selection: ?Range(u64) = .none;
    composed: Range(u64) = 0 .. 0;
    /// The part of it that the input method would change next.
    chosen: Range(u64) = 0 .. 0;
};

/// The text as it will be if what is composed lands in the place of `selection`.
const composed_in := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    content: String,
    selection: Range(u64),
) -> Result(Shown, arena.OutOfMemory) {
    let composing := interface.state.given.composing;
    let words := returns_drop(context.temporary, composing.text)!;
    let mut whole := text.Buffer.create(context.temporary);
    whole.reserve(content.count + words.count)!;
    whole.write(content[..selection.start])!;
    whole.write(words)!;
    whole.write(content[selection.end..])!;
    let mut rows := Rows.create(context.temporary);
    rows_find(interface, page, whole.view(), &mut rows)!;

    // The system's own numbers, which are not trusted.
    let first := selection.start + offset_valid(words, composing.start);
    let last := selection.start + offset_valid(words, u64.(composing.start) + composing.count);
    let end := selection.start + words.count;
    return .{
        content = whole.view(),
        rows = rows.items,
        caret = .some(end),
        composed = selection.start .. end,
        chosen = first .. last,
    };
};

/// Where `place` is declared so that it stands at itself in a mirrored window, the letters around it not being mirrored.
const mirrored := fn(interface: *Interface($State, $presenter), place: Rect, around: Rect) -> Rect {
    let mut kept := place;
    if interface.is_mirrored() {
        kept.x = interface.mirror_keep_x(place.far().x, around);
    }
    return kept;
};

/// A flat bar over the row at `y`. Mirrored it stays in the text's own order: code reads from the left in a window that is
/// read from the right too.
const bar_draw := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: Color,
) {
    // It stands on the bottom of its row, which one as high as the row fills.
    let top := y + page.line - height;
    let bar: Rect = .{ x = math.round(x), y = top, width = math.max(math.round(width), 1.0), height };
    interface.draw(.{ content = .rule, bounds = mirrored(interface, bar, page.area), color });
};

const words_draw := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    x: f32,
    y: f32,
    width: f32,
    words: String,
    color: Color,
) {
    let place: Rect = .{ x = math.round(x), y, width, height = page.line };
    interface.draw(
        .{
            content = .label(
                .{ room = width, overflow = .visible, align = if interface.is_mirrored() { .end } else { .start } },
            ),
            bounds = mirrored(interface, place, page.area),
            role = page.role,
            label = words,
            color,
        },
    );
};

/// The bytes of `range` that lie on `row` as bars, one for each stretch of letters that stand together.
const range_draw := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    content: String,
    row: Range(u64),
    range: Range(u64),
    at: f32x2,
    height: f32,
    color: Color,
) {
    let start := math.max(range.start, row.start);
    let end := math.min(range.end, row.end);
    if start >= end {
        return;
    }
    let line := interface.line(content[row.start .. row.end]);
    for span in interface.line_spans(page.role, &line, start - row.start .. end - row.start) {
        bar_draw(interface, page, at.x + span.x, at.y, span.y - span.x, height, color);
    }
};

/// The coloured spans of a line, as far as they lie on `row`: a label for each, and none for spaces or out of sight.
const spans_draw := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    content: String,
    row: Range(u64),
    line_first: u64,
    spans: Slice(*code_syntax.Span),
    at: f32x2,
) {
    let style := &interface.look().style;
    // One run where all letters are drawn as they are stored, which the bytes of the line tell without resolving levels.
    let line := content[row.start .. row.end];
    let mut runs: bidi.Runs = .{};
    if bidi.has_right_to_left(line) {
        runs = bidi.runs_of(line);
    } else if line.count > 0 {
        _ = runs.push(.{ offset = 0, count = line.count, level = 0 });
    }
    let mut run_x := at.x;

    for run in runs.view() {
        if run_x >= page.area.far().x {
            return;
        }
        let run_start := row.start + run.offset;
        let run_end := row.start + run.end();
        let is_backward := run.is_leftward();
        let run_width := if is_backward { width_of(interface, page.role, content[run_start .. run_end]) } else { 0.0 };
        // Each span starts where the last one ended, so the row is measured once and not once for every span.
        let mut used: f32 = 0.0;
        for span in spans {
            let start := math.max(line_first + span.start, run_start);
            let end := math.min(line_first + span.end, run_end);
            if start >= end {
                continue;
            }
            let words := content[start .. end];
            let width := width_of(interface, page.role, words);
            let x := if is_backward { run_x + run_width - used - width } else { run_x + used };
            used += width;
            let is_seen := x + width > page.area.x and x < page.area.far().x;
            if is_seen and text.trim(words) != "" {
                words_draw(interface, page, x, at.y, width, words, token_color(style, span.token));
            }
            if not is_backward and run_x + used >= page.area.far().x {
                return;
            }
        }
        run_x += used;
    }
};

const ground_draw := fn(interface: *mut Interface($State, $presenter), page: *Page, is_editing: b8) {
    let style := &interface.look().style;
    let area := page.area;
    let paper := if page.is_code { style.panel } else { style.track };
    interface.draw(.{ content = .stripe, bounds = area, color = paper });
    if area.x > page.bounds.x {
        let gutter: Rect = .{
            x = page.bounds.x,
            y = page.bounds.y,
            width = area.x - page.bounds.x,
            height = page.bounds.height,
        };
        interface.draw(.{ content = .stripe, bounds = gutter, color = style.track });
    }
    if not page.is_code and is_editing {
        let height := math.max(math.round(page.cell * UNDERLINE_HEIGHT), 1.0);
        let bounds: Rect = .{ x = area.x, y = area.far().y - height, width = area.width, height };
        interface.draw(.{ content = .rule, bounds, color = style.accent });
    }
};

const numbers_draw := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *TextView,
    shown: Range(u64),
) {
    let color := interface.look().style.text_dim;
    let margin := page.origin.x - page.area.x;
    let width := math.max(page.area.x - page.bounds.x - margin * 2.0, 1.0);
    for index in shown {
        interface.draw(
            .{
                content = .label(.{ room = width, overflow = .visible, align = .end }),
                bounds = .{ x = page.bounds.x + margin, y = row_y(page, view, index), width, height = page.line },
                role = page.role,
                label = f"{index + 1}",
                color,
            },
        );
    }
};

const row_y := fn(page: *Page, view: *TextView, index: u64) -> f32 {
    return math.round(page.origin.y + convert.round_nearest(f32, index) * page.line - view.scroll.y);
};

/// Behind the letters of row `index`: the band of the caret's line, the match and the selection.
const row_marks_draw := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *TextView,
    shown: *Shown,
    row: Range(u64),
    is_caret_row: b8,
    at: f32x2,
) {
    let content := shown.content;
    let color := interface.look().style.selection;
    if is_caret_row and view.has_line_band {
        let bounds: Rect = .{ x = page.area.x, y = at.y, width = page.area.width, height = page.line };
        let band := present.color_with_alpha(color, color.alpha * BAND_SHARE);
        interface.draw(.{ content = .stripe, bounds, color = band });
    }
    let match_color := present.color_with_alpha(color, color.alpha * MATCH_SHARE);
    range_draw(interface, page, content, row, shown.match, at, page.line, match_color);

    let .some(chosen) := shown.selection else {
        return;
    };
    range_draw(interface, page, content, row, chosen, at, page.line, color);
    // A selection that goes on in the next row reaches to the edge of the box. One that starts at a wrap is the next
    // row's alone, and one that starts at a newline is this row's.
    let ends_line := row.end == content.count or content.bytes()[row.end] == '\n';
    let starts_before := if ends_line { chosen.start <= row.end } else { chosen.start < row.end };
    if starts_before and chosen.end > row.end {
        let end_x := at.x + width_of(interface, page.role, content[row.start .. row.end]);
        if end_x < page.area.far().x {
            bar_draw(interface, page, end_x, at.y, page.area.far().x - end_x, page.line, color);
        }
    }
};

const rows_draw := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    view: *mut TextView,
    shown: *Shown,
    in_sight: Range(u64),
) {
    let content := shown.content;
    let rows := shown.rows;
    let style := &interface.look().style;
    let caret_row: ?u64 = if let .some(caret) := shown.caret { .some(row_of(rows, caret)) } else { .none };
    let underline := math.max(math.round(page.cell * UNDERLINE_HEIGHT * 0.5), 1.0);

    // Colours are found for whole lines, since what a wrapped row begins inside of is known only from the line's start.
    let mut line := 0 .. 0;
    let mut syntax: code_syntax.State = .closed;
    let mut room: code_syntax.Spans = .{};
    let mut spans: Slice(*code_syntax.Span) = .{};
    let is_colored := view.language != .plain;

    for index in in_sight {
        let row := row_range(rows, content, index);
        let at: f32x2 = .{ page.origin.x - view.scroll.x, row_y(page, view, index) };
        let is_caret_row := caret_row == .some(index);
        row_marks_draw(interface, page, view, shown, row, is_caret_row, at);

        if is_colored {
            if index == in_sight.start {
                line = line_start(content, row.start) .. line_end(content, row.start);
                syntax = syntax_state_at(view, content, line.start);
                spans = code_syntax.highlight(view.language, content[line.start .. line.end], &mut syntax, room[..]);
            } else if row.start > line.end {
                line = row.start .. line_end(content, row.start);
                spans = code_syntax.highlight(view.language, content[line.start .. line.end], &mut syntax, room[..]);
            }
            spans_draw(interface, page, content, row, line.start, spans, at);
        } else if row.end > row.start {
            // As wide as the whole row and cut by the clip, so one longer than the box reads as scrolled and not as
            // letters that ran out of it.
            let words := content[row.start .. row.end];
            let width := math.max(page.room.x + view.scroll.x, width_of(interface, page.role, words));
            words_draw(interface, page, at.x, at.y, width, words, style.text.normal);
        }

        range_draw(interface, page, content, row, shown.composed, at, underline, style.text_dim);
        range_draw(interface, page, content, row, shown.chosen, at, underline * 2.0, style.accent);

        // Without a blink, so a picture of it is the same whenever it was taken.
        let has_selection := if let .some(selection) := shown.selection {
            selection.end > selection.start
        } else {
            false
        };
        if is_caret_row and not has_selection and let .some(caret) := shown.caret {
            let x := at.x + caret_x(interface, page, content, row, caret);
            bar_draw(interface, page, x, at.y, page.cell * CARET_WIDTH, page.line, style.accent);
        }
    }
};

const view_draw := fn(interface: *mut Interface($State, $presenter), page: *Page, view: *mut TextView, shown: *Shown) {
    let is_editing := shown.caret is .some(_);
    // The clip is the box: a panel that fits its content cuts nothing, and a long line would run over its edge.
    let top := interface.state.top();
    let clip_before := top.clip;
    defer top.clip = clip_before;
    top.clip = clip_before.intersection(page.bounds);

    // A part of a row at each end.
    let in_sight := view.first_row .. math.min(view.first_row + view.visible_rows + 2, shown.rows.count);
    ground_draw(interface, page, is_editing);
    if page.is_code {
        numbers_draw(interface, page, view, in_sight);
    }
    top.clip = clip_before.intersection(page.area);
    if shown.content == "" and not is_editing and page.placeholder != "" {
        let color := interface.look().style.text_dim;
        words_draw(interface, page, page.origin.x, page.origin.y, page.room.x, page.placeholder, color);
        return;
    }
    rows_draw(interface, page, view, shown, in_sight);
};

// The views.

const view_run := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    widget: *present.WidgetState,
    source: *mut text.Buffer,
    view: *mut TextView,
) -> Result(void, arena.OutOfMemory) {
    let state := &mut interface.state;
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);

    let mut rows := Rows.create(context.temporary);
    rows_find_kept(interface, page, source.view(), &mut rows, &mut view.memory.rows)!;

    let mut is_following := false;
    if state.is_input() and state.editor.owner == page.id and state.is_typing_over(widget) {
        _ = composition_keep(interface, source, view)!;
        state.typing_stop();
        view.memory.is_selecting = false;
        rows_find_kept(interface, page, source.view(), &mut rows, &mut view.memory.rows)!;
    } else if state.is_input() and not widget.is_disabled {
        state.field_note(page.bounds);
        if state.editor.owner == page.id {
            is_following = typing_run(interface, page, widget, source, view, &mut rows)!;
        } else if widget.is_activated or state.focus_tabbed == page.id or state.typing_waited(page.id) is .some(_) {
            let was_waiting := state.typing_waited(page.id) is .some(_);
            is_following = typing_begin(interface, page, view, source.view(), rows.items);
            if is_following and was_waiting {
                // The letters of this pass were meant for it already.
                _ = typing_run(interface, page, widget, source, view, &mut rows)!;
            }
        }
    }
    let is_editing := state.editor.owner == page.id;
    let content := source.view();
    if content.count > view.bytes_max and not view.memory.is_length_logged {
        view.memory.is_length_logged = true;
        log.warn("a text is longer than its view lets it grow", .{ bytes = content.count, bytes_max = view.bytes_max });
    }
    if is_editing {
        // The caller may have changed the text between the two passes too.
        state.editor.caret = offset_valid(content, state.editor.caret);
        state.editor.anchor = offset_valid(content, state.editor.anchor);
    }
    if view.match.end > content.count or view.match.start > view.match.end {
        view.match = 0 .. 0;
    }
    view.match = offset_valid(content, view.match.start) .. offset_valid(content, view.match.end);

    let mut shown: Shown = .{ content, rows = rows.items, match = view.match };
    if is_editing {
        let selection := selection_of(&state.editor);
        shown.caret = .some(state.editor.caret);
        shown.selection = .some(selection);
        if state.given.composing.text.count > 0 {
            shown = composed_in(interface, page, content, selection)!;
            is_following = true;
        }
    }

    let height := convert.round_nearest(f32, shown.rows.count) * page.line;
    let scroll_max := math.max(height - page.room.y, 0.0);
    if state.is_input() {
        if view.memory.is_reveal_asked {
            match_reveal(interface, page, view, content, rows.items);
            view.memory.is_reveal_asked = false;
        }
        wheel_run(interface, page, view, scroll_max);
        if is_following and let .some(caret) := shown.caret {
            caret_follow(interface, page, view, shown.content, shown.rows, caret);
        }
    }
    // Last, so that nothing above leaves the text. A row that wraps is never wider than its box.
    view.scroll.y = math.clamp(view.scroll.y, 0.0 ..= scroll_max);
    view.scroll.x = if page.is_code { math.max(view.scroll.x, 0.0) } else { 0.0 };

    view.cursor = if is_editing { .some(cursor_in(page, rows.items, content, state.editor.caret)) } else { .none };
    // A code editor's rows are its lines.
    view.lines = if page.is_code { rows.items.count } else { lines_count(content) };
    view.first_row = math.min(convert.saturate(u64, math.floor(view.scroll.y / page.line)), shown.rows.count - 1);
    view.visible_rows = math.max(convert.saturate(u64, math.floor(page.room.y / page.line)), 1);

    if state.is_input() and let .some(caret) := shown.caret {
        // Where what an input method offers is to stand beside.
        let index := row_of(shown.rows, caret);
        let row := row_range(shown.rows, shown.content, index);
        let bounds: Rect = .{
            x = page.origin.x - view.scroll.x + caret_x(interface, page, shown.content, row, caret),
            y = row_y(page, view, index),
            width = math.max(page.cell * CARET_WIDTH, 1.0),
            height = page.line,
        };
        state.typing_start(page.id, mirrored(interface, bounds, page.area), .multiline);
    }
    if interface.is_drawn(page.bounds) {
        view_draw(interface, page, view, &shown);
    }
};

const view_list := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    source: *text.Buffer,
    view: *TextView,
    label: String,
    is_refused: b8,
    site: meta.Location,
) {
    if not interface.is_drawn(page.bounds) {
        return;
    }
    let object := interface.listing.row(&TEXT_VIEW, page.id, label, interface.pass(), site);
    let editor := &interface.state.editor;
    let is_editing := editor.owner == page.id;
    let bytes := source.view().count;
    let selected := if is_editing { editor.selection(bytes) } else { 0 .. 0 };
    context.live.state_set(object, if is_editing { 1 } else { 0 });
    context.live.capacity_set(object, NUMBER_BYTES, view.bytes_max);
    context.live.set(object, NUMBER_BYTES, bytes);
    context.live.set(object, NUMBER_LINES, view.lines);
    context.live.set(object, NUMBER_FIRST_ROW, view.first_row);
    context.live.set(object, NUMBER_ROWS_IN_SIGHT, view.visible_rows);
    context.live.set(object, NUMBER_CARET_LINE, if let .some(cursor) := view.cursor { cursor.line + 1 } else { 0 });
    context.live.set(object, NUMBER_SELECTED, selected.end - selected.start);
    if is_refused and not view.memory.is_refusal_logged {
        context.live.failed(object, "no memory to show the text");
    }
};

/// Runs the view and says once, and not with every pass, that memory ran out under it.
const view_run_logged := fn(
    interface: *mut Interface($State, $presenter),
    page: *Page,
    widget: *present.WidgetState,
    source: *mut text.Buffer,
    view: *mut TextView,
    label: String,
    site: meta.Location,
) -> b8 {
    view.memory.id = page.id;
    view.is_changed = false;
    // Only here, as the pass that draws comes before the next one that lets a find bar read it.
    if interface.state.is_input() {
        view.is_find_asked = false;
    }
    let is_refused := view_run(interface, page, widget, source, view) is .error(_);
    view_list(interface, page, source, view, label, is_refused, site);
    if is_refused and not view.memory.is_refusal_logged {
        log.warn(
            "no memory to show a text",
            .{ widget = label, bytes = source.view().count, language = view.language },
        );
    }
    view.memory.is_refusal_logged = is_refused;
    return view.is_changed;
};

/// A code editor over all the room its container has, line numbers beside letters of one width. `id` only names it.
/// True where the text changed.
///
/// A click sets the caret, a drag selects and a second click takes the word. Up and down keep the column, home and end
/// go to the ends of the line, enter splits it and tab inserts `view.tab_width` spaces, which shift and tab take from the
/// start of the line. Control goes with A, C, X, V, Z and Y, with shift and Z to redo, with an arrow or an eraser for a
/// word, and with F to ask a find bar to open. Escape and a press outside end the typing.
@trace("ui.code_editor")
pub const Interface.code_editor := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    source: *mut text.Buffer,
    view: *mut TextView,
    site: meta.Location = meta.caller(),
) -> b8
requires view.bytes_max <= TEXT_BYTES_MAX and source.view().count <= u32.maximum
{
    let look := interface.look();
    // The mono face may still be loading, and then the panel's stands in for it.
    let role: ui.TextRole = if look.line_height(.mono) > 0.0 { .mono } else { interface.role() };
    let line := look.line_height(role);
    let grown := ui.grow(1.0);
    if line <= 0.0 {
        // No face is there at all. The room is taken all the same, so the layout does not jump when one comes.
        interface.state.place(grown, .{ 0.0, 0.0 }, true);
        return false;
    }

    let margin := math.round(look.padding * 0.5);
    let cell := math.max(interface.text_width(role, "0"), 1.0);
    let lines := lines_count(source.view());
    let digits := math.max(digits_count(lines), NUMBER_DIGITS_MIN);
    let gutter := math.round(convert.round_nearest(f32, digits) * cell + margin * 2.0);
    let lines_natural := convert.round_nearest(f32, math.min(lines, NATURAL_LINES_MAX) + 1);
    let natural: f32x2 = .{ gutter + cell * NATURAL_COLUMNS, lines_natural * line };

    let bounds := interface.state.place(grown, natural, true);
    let widget := interface.widget(id, bounds, false, site);
    if widget.id == 0 {
        return false;
    }
    let area: Rect = .{
        x = bounds.x + gutter,
        y = bounds.y,
        width = math.max(bounds.width - gutter, 1.0),
        height = bounds.height,
    };
    let page: Page = .{
        id = widget.id,
        role,
        is_code = true,
        bounds,
        area,
        origin = .{ area.x + margin, area.y },
        room = .{ math.max(area.width - margin * 2.0, 1.0), area.height },
        line,
        cell,
    };
    return view_run_logged(interface, &page, &widget, source, view, id, site);
};

/// A form's field for a note or a message: `label` on a line of its own, and under it a box as wide as the container.
/// It edits as a code editor does, but tab goes on to the next widget, a line too long for the box wraps, and up, down,
/// home and end go by rows. True where the text changed.
@trace("ui.text_area")
pub const Interface.text_area := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    source: *mut text.Buffer,
    view: *mut TextView,
    options: TextArea = .{},
    site: meta.Location = meta.caller(),
) -> b8
requires options.rows > 0 and view.bytes_max <= TEXT_BYTES_MAX and source.view().count <= u32.maximum
{
    let look := interface.look();
    let role := interface.role();
    let line := look.line_height(role);
    if line <= 0.0 {
        interface.place(.{ 0.0, 0.0 }, true);
        return false;
    }

    let margin := math.round(look.padding * 0.5);
    let caption := line + look.spacing;
    let height := convert.round_nearest(f32, options.rows) * line + margin * 2.0;
    let width := math.max(math.ceil(interface.text_width(role, label)), line * AREA_WIDTH_LINES);
    let whole := interface.place(.{ width, caption + height }, true);
    let widget := interface.widget(label, whole, false, site);
    if widget.id == 0 {
        return false;
    }

    if interface.is_drawn(whole) {
        interface.draw(
            .{
                content = .label(.{ room = whole.width, overflow = .visible }),
                bounds = .{ x = whole.x, y = whole.y, width = whole.width, height = line },
                role,
                label = interface.text_cut(role, label, whole.width),
                color = if widget.is_disabled { look.style.text.disabled } else { look.style.text.normal },
            },
        );
    }

    let box: Rect = .{ x = whole.x, y = whole.y + caption, width = whole.width, height };
    let page: Page = .{
        id = widget.id,
        role,
        is_code = false,
        bounds = box,
        area = box,
        origin = .{ box.x + margin, box.y + margin },
        room = .{ math.max(box.width - margin * 2.0, 1.0), math.max(height - margin * 2.0, line) },
        line,
        cell = math.max(interface.text_width(role, "0"), 1.0),
        placeholder = options.placeholder,
    };
    return view_run_logged(interface, &page, &widget, source, view, label, site);
};

// Finding.

/// The words of a find bar, for a caller who translates them.
pub const FindWords := struct {
    query: String = "find";
    replacement: String = "with";
    previous: String = "previous";
    next: String = "next";
    replace: String = "replace";
    all: String = "all";
    close: String = "close";
    none: String = "no matches";
    match_case: String = "match case";
    whole_word: String = "whole word";
};

/// A find bar's state, which the caller keeps from pass to pass.
pub const Find := struct {
    query: text.Buffer;
    replacement: text.Buffer;
    /// Control and F in the view open it, its own button closes it.
    is_open: b8 = false;
    /// Without it a letter of any script matches in either case, and `ß` matches `ss`.
    has_match_case: b8 = false;
    /// Leaves out a match with a letter, a digit, an underscore or a character beyond ASCII right beside it.
    has_whole_word: b8 = false;
    words: FindWords = .{};

    // What the last pass found.

    /// How often the query occurs, no two overlapping.
    matches: u64 = 0;
    /// Which of them the view shows, from 1.
    current: ?u64 = .none;
    /// The last replacement was refused, since its result had not fitted. Nothing of it was done.
    is_refused: b8 = false;

    memory: FindMemory = .{};
};

@opaque
pub const FindMemory := struct {
    /// The query takes the keyboard in the next pass.
    is_typing_started: b8 = false;
    /// What `matches` and `current` were counted over, `.none` before the first time.
    counted: ?u64 = .none;
};

pub const Find.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> Find {
    return .{ query = text.Buffer.create(memory, site), replacement = text.Buffer.create(memory, site) };
};

/// A text and what is looked for in it. The query is never empty.
const Search := struct {
    content: String;
    query: String;
    has_match_case: b8;
    has_whole_word: b8;
};

const Find.search := fn(find: *Find, content: String) -> ?Search {
    let query := find.query.view();
    if query.count == 0 {
        return .none;
    }
    return .some(.{ content, query, has_match_case = find.has_match_case, has_whole_word = find.has_whole_word });
};

/// Whether `range`, which may be from before an edit, still holds a match.
const Search.is_match := fn(search: *Search, range: Range(u64)) -> b8 {
    let content := search.content;
    if range.end > content.count or not content.is_boundary(range.start) or not content.is_boundary(range.end) {
        return false;
    }
    let words := content[range];
    let is_same := if search.has_match_case {
        words == search.query
    } else {
        text.equal_ignore_case(words, search.query)
    };
    return is_same and not (search.has_whole_word and search.is_joined(range));
};

const Search.is_joined := fn(search: *Search, range: Range(u64)) -> b8 {
    let bytes := search.content.bytes();
    return (range.start > 0 and is_word_byte(bytes[range.start - 1]))
        or (range.end < bytes.count and is_word_byte(bytes[range.end]));
};

/// The first match at or after `from`. Its length may differ from the query's, for `ß` is as long as `ss` and `ẞ` is not.
const Search.first := fn(search: *Search, from: u64) -> ?Range(u64) {
    let content := search.content;
    let mut start := from;
    while start < content.count limit iterations content.count {
        let found := if search.has_match_case {
            let at := text.find_with(content, search.query, .{ from = start })?;
            at .. at + search.query.count
        } else {
            text.find_ignore_case(content, search.query, start)?
        };
        // Left out are a part of a word, and a query that ends within what one character folds to, as `s` does in `ß`.
        if search.is_match(found) {
            return found;
        }
        start = edit.next_of(content, found.start);
    }
    return .none;
};

/// The first at or after `from`, and from the start again where there is none.
const Search.next := fn(search: *Search, from: u64) -> ?Range(u64) {
    let found := search.first(from);
    return if found is .some(_) { found } else { search.first(0) };
};

/// The last that starts before `before`, and the last of all where none does. It walks from the front, as the count
/// does, so both agree on which of several overlapping places are matches.
const Search.previous := fn(search: *Search, before: u64) -> ?Range(u64) {
    let mut last: ?Range(u64) = .none;
    let mut last_before: ?Range(u64) = .none;
    let mut from: u64 = 0;
    while let .some(found) := search.first(from) limit iterations search.content.count {
        last = .some(found);
        if found.start < before {
            last_before = last;
        }
        from = found.end;
    }
    return if last_before is .some(_) { last_before } else { last };
};

/// Everything a count depends on, as one number. Hashing is much faster than comparing at every byte, so a bar at rest
/// does only that.
const count_key := fn(find: *Find, view: *TextView, content: String) -> u64 {
    let mut hasher := hash.Hasher.create(0);
    hasher.write(content.bytes());
    hasher.write(find.query.view().bytes());
    hasher.write_word(if find.has_match_case { 1 } else { 0 });
    hasher.write_word(if find.has_whole_word { 1 } else { 0 });
    hasher.write_word(view.match.start);
    hasher.write_word(view.match.end);
    return hasher.finish();
};

const Find.count := fn(find: *mut Find, view: *TextView, content: String) {
    let key := count_key(find, view, content);
    if find.memory.counted == .some(key) {
        return;
    }
    find.memory.counted = .some(key);
    find.matches = 0;
    find.current = .none;
    let .some(search) := find.search(content) else {
        return;
    };
    let mut from: u64 = 0;
    while let .some(found) := search.first(from) limit iterations content.count {
        find.matches += 1;
        if found == view.match {
            find.current = .some(find.matches);
        }
        from = found.end;
    }
};

/// Shows the match at `found`, or none. With `is_revealed` the view scrolls to it.
const match_show := fn(view: *mut TextView, found: ?Range(u64), is_revealed: b8) {
    if let .some(range) := found {
        view.match = range;
        view.memory.is_reveal_asked = view.memory.is_reveal_asked or is_revealed;
    } else {
        view.match = 0 .. 0;
    }
};

/// What was pressed on the bar in this pass.
const Asked := struct {
    is_searched: b8 = false;
    is_previous: b8 = false;
    is_next: b8 = false;
    is_replaced: b8 = false;
    is_all: b8 = false;
    is_closed: b8 = false;
};

const bar_declare := fn(interface: *mut Interface($State, $presenter), find: *mut Find) -> Asked {
    let words := find.words;
    let row: ui.Panel = .{ direction = .row, width = ui.grow(1.0), is_frameless = true };
    let mut asked: Asked = .{};

    let mut query_row := row;
    query_row.align = .center;
    if interface.panel_begin("query_row", query_row) {
        defer interface.panel_end();
        interface.size_next(ui.grow(1.0));
        asked.is_searched = interface.text_input(
            words.query,
            &mut find.query,
            .{ bytes_max = QUERY_BYTES_MAX, is_typing_started = find.memory.is_typing_started },
        );
        asked.is_next = interface.is_submitted();
        if interface.state.is_input() {
            find.memory.is_typing_started = false;
        }
        interface.label(if find.matches == 0 { words.none } else { f"{find.current.or(0)}/{find.matches}" });
        asked.is_previous = interface.button(words.previous);
        // Declared before `or`, which would leave the button out where return was pressed.
        let is_next_pressed := interface.button(words.next);
        asked.is_next = asked.is_next or is_next_pressed;
    }
    if interface.panel_begin("replace_row", row) {
        defer interface.panel_end();
        interface.size_next(ui.grow(1.0));
        interface.text_input(words.replacement, &mut find.replacement, .{ bytes_max = QUERY_BYTES_MAX });
        asked.is_replaced = interface.button(words.replace);
        asked.is_all = interface.button(words.all);
        asked.is_closed = interface.button(words.close);
    }
    if interface.panel_begin("option_row", row) {
        defer interface.panel_end();
        let is_case_changed := interface.checkbox(words.match_case, &mut find.has_match_case);
        let is_word_changed := interface.checkbox(words.whole_word, &mut find.has_whole_word);
        asked.is_searched = asked.is_searched or is_case_changed or is_word_changed;
    }
    return asked;
};

/// Puts `value` in the place of `range` for a bar, whose own field has the keyboard, so no caret moves. False where the
/// result would not fit: then nothing is done, rather than a part of it.
const Find.replace_range := fn(
    find: *mut Find,
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
    range: Range(u64),
    value: String,
) -> b8 {
    let result := source.view().count - (range.end - range.start) + value.count;
    find.is_refused = result > bytes_limit(source, view);
    if find.is_refused {
        log.warn("a replacement does not fit its text", .{ bytes = result, bytes_max = view.bytes_max });
        return false;
    }

    // The history belongs to whatever has the keyboard, which is the bar, and this edit is the view's to take back.
    let editor := &mut interface.state.editor;
    let owner := editor.owner;
    let caret := editor.caret;
    let anchor := editor.anchor;
    let mut target := edit.target_of(source, bytes_limit(source, view));
    editor.owner = view.memory.id;
    editor.caret_set(range.end, false);
    _ = editor.replace(&mut target, range, value, .other, true);
    editor.owner = owner;
    editor.caret = caret;
    editor.anchor = anchor;
    return true;
};

/// Everything from the first match to the last as one edit, so it is undone as one step.
const Find.replace_all := fn(
    find: *mut Find,
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
) -> Result(b8, arena.OutOfMemory) {
    let content := source.view();
    let .some(search) := find.search(content) else {
        return false;
    };
    let .some(first) := search.first(0) else {
        return false;
    };
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut result := text.Buffer.create(context.temporary);
    let mut from := first.start;
    while let .some(found) := search.first(from) limit iterations content.count {
        result.write(content[from .. found.start])!;
        result.write(find.replacement.view())!;
        from = found.end;
    }
    return find.replace_range(interface, source, view, first.start .. from, result.view());
};

/// What the bar was asked for. True where the text changed.
const Find.run := fn(
    find: *mut Find,
    interface: *mut Interface($State, $presenter),
    source: *mut text.Buffer,
    view: *mut TextView,
    asked: Asked,
) -> Result(b8, arena.OutOfMemory) {
    let content := source.view();
    let .some(search) := find.search(content) else {
        view.match = 0 .. 0;
        return false;
    };
    if asked.is_closed {
        view.match = 0 .. 0;
        return false;
    }
    let match := view.match;
    let around := offset_valid(content, match.start);
    let is_shown := not asked.is_searched
        and match.end > match.start
        and search.is_match(match);

    if asked.is_replaced and is_shown {
        if not find.replace_range(interface, source, view, match, find.replacement.view()) {
            return false;
        }
        // The text moved, so it is searched anew, after what was put in.
        let .some(rest) := find.search(source.view()) else {
            return true;
        };
        match_show(view, rest.next(match.start + find.replacement.view().count), true);
        return true;
    }
    if asked.is_all {
        view.match = 0 .. 0;
        return find.replace_all(interface, source, view);
    }
    if asked.is_previous {
        match_show(view, search.previous(if is_shown { match.start } else { content.count }), true);
    } else if asked.is_next {
        match_show(view, search.next(if is_shown { match.end } else { around }), true);
    } else if not is_shown and find.memory.counted != .some(count_key(find, view, content)) {
        // Typing in the bar goes to the match. Typing in the view moves the match along and leaves the view with its
        // caret. A bar that has found nothing looks again only when something changed.
        match_show(view, search.next(around), asked.is_searched);
    }
    return false;
};

/// A bar that finds and replaces in `source`, which `view` shows. Declare it before the view, so that a match it moves
/// to shows in the same pass. Nothing stands there while it is closed. Return in the query goes on to the next match.
/// A replacement is an edit of the view's, which control and Z in the view take back. True where the text changed.
@trace("ui.find_bar")
pub const Interface.find_bar := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    find: *mut Find,
    source: *mut text.Buffer,
    view: *mut TextView,
    site: meta.Location = meta.caller(),
) -> b8
requires view.bytes_max <= TEXT_BYTES_MAX and source.view().count <= u32.maximum
{
    let is_input := interface.state.is_input();
    if is_input and view.is_find_asked {
        find.is_open = true;
        find.memory.is_typing_started = true;
        view.is_find_asked = false;
    }
    if not find.is_open {
        return false;
    }
    if not interface.panel_begin(id, .{ width = ui.grow(1.0), is_frameless = true }, site) {
        return false;
    }
    let asked := bar_declare(interface, find);
    interface.panel_end();
    if not is_input {
        return false;
    }

    let is_changed := switch find.run(interface, source, view, asked) {
        case .value(changed): { changed };
        case .error(_): {
            log.warn("no memory to replace in a text", .{ widget = id, bytes = source.view().count });
            false
        };
    };
    find.is_open = not asked.is_closed;
    find.count(view, source.view());
    return is_changed;
};
