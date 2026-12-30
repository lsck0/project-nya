//! The presenter for a terminal. A button is `[ save ]`, a toggle `[x] sound`, a panel a frame of box lines and a
//! slider a bar of blocks: not a picture of a window made of letters, but what terminal programs have always drawn.
//! Focus shows twice, as reverse video and as `‹ ›` for the brackets, so it reads without colour.
//!
//! ```nya
//! let mut screen := terminal.Terminal.open(.{ is_alternate_screen = true, has_mouse = true })!;
//! defer screen.close();
//! let mut grid := cells.Cells.create()!;
//! defer grid.destroy();
//! let mut interface := ui.Interface(cells.Cells, cells.PRESENTER).create(&mut grid);
//! while is_running limit none {
//!     screen.clear();
//!     grid.reset();
//!     menu(&mut interface);
//!     grid.present(&screen);
//!     screen.present();
//! }
//! ```
//!
//! The grid is a value: `text` gives it as lines, for a test and for a person to compare. What a terminal cannot do is
//! left out and never faked: corners, shadows, blur, growth on focus, text of two sizes, mirroring, and pictures,
//! for which one mark stands. `Terminal.image_draw` puts a real one beside the interface where the terminal can.
//!
//! Two things of writing are lost. A cell holds one character, so a mark that combines with the letter before it is left
//! out, and a letter with its accent in one character is not. Text from right to left is written in the order it is
//! stored: some terminals turn it round themselves, and in the others it reads backwards.
scope cells;

const arena := scope "std/arena";
const chart := scope "engine/ui/desktop/chart";
const convert := scope "std/convert";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const qr := scope "std/qr";
const readout := scope "engine/ui/game/readout";
const terminal := scope "std/terminal";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ Color, Hsv, WHITE } := scope "std/color";
const .{ Rect } := scope "std/rect";

/// A box line is as thin as a terminal goes, so a hairline's alpha is raised until it can be seen, 0.09 to 0.36.
const HAIRLINE_GAIN: f32 = 4.0;

/// How much of the accent washes a chosen row. The row's own colours still read on it.
const CHOSEN_WASH: f32 = 0.32;

const HUE_DEGREES: f32 = 360.0;

/// Far beyond any grid, so that sums of cells never leave an `s32`.
const CELLS_FAR: f32 = 1000000.0;

/// The block characters fill a cell from its bottom in this many steps.
const EIGHTHS: s32 = 8;

/// A character, and what stands for it where the font has no such thing.
const Glyph := struct {
    character: char;
    ascii: char;
};

const FRAME_TOP_LEFT: Glyph = .{ character = '\u{250C}', ascii = '+' };
const FRAME_TOP_RIGHT: Glyph = .{ character = '\u{2510}', ascii = '+' };
const FRAME_BOTTOM_LEFT: Glyph = .{ character = '\u{2514}', ascii = '+' };
const FRAME_BOTTOM_RIGHT: Glyph = .{ character = '\u{2518}', ascii = '+' };
const FRAME_ACROSS: Glyph = .{ character = '\u{2500}', ascii = '-' };
const FRAME_DOWN: Glyph = .{ character = '\u{2502}', ascii = '|' };
const OPEN: Glyph = .{ character = '[', ascii = '[' };
const CLOSE: Glyph = .{ character = ']', ascii = ']' };
const FOCUS_OPEN: Glyph = .{ character = '\u{2039}', ascii = '<' };
const FOCUS_CLOSE: Glyph = .{ character = '\u{203A}', ascii = '>' };
const ROUND_OPEN: Glyph = .{ character = '(', ascii = '(' };
const ROUND_CLOSE: Glyph = .{ character = ')', ascii = ')' };
const ON: Glyph = .{ character = 'x', ascii = 'x' };
const OFF: Glyph = .{ character = ' ', ascii = ' ' };
const DOT: Glyph = .{ character = '\u{2022}', ascii = '*' };
const CHOSEN: Glyph = .{ character = '\u{2023}', ascii = '*' };
const TRACK: Glyph = .{ character = '\u{2591}', ascii = '-' };
const FULL: Glyph = .{ character = '\u{2588}', ascii = '#' };
const DOWN: Glyph = .{ character = '\u{25BE}', ascii = 'v' };
const UP: Glyph = .{ character = '\u{25B4}', ascii = '^' };
const RIGHT: Glyph = .{ character = '\u{25B8}', ascii = '>' };
const UNDERLINE: Glyph = .{ character = '\u{2501}', ascii = '=' };
const ELLIPSIS: Glyph = .{ character = '\u{2026}', ascii = '~' };
const PICTURE: Glyph = .{ character = '\u{25AA}', ascii = '*' };
/// Two modules of a QR code in one cell.
const HALF_UPPER: char = '\u{2580}';
const CURSOR: Glyph = .{ character = '+', ascii = '+' };
const SEGMENT: Glyph = .{ character = '\u{25AE}', ascii = '#' };

/// One eighth to eight.
const BLOCKS: Glyph[8] = .{
    .{ character = '\u{2581}', ascii = '_' },
    .{ character = '\u{2582}', ascii = '_' },
    .{ character = '\u{2583}', ascii = '-' },
    .{ character = '\u{2584}', ascii = '-' },
    .{ character = '\u{2585}', ascii = '=' },
    .{ character = '\u{2586}', ascii = '=' },
    .{ character = '\u{2587}', ascii = '#' },
    .{ character = '\u{2588}', ascii = '#' },
};

const mark_glyph := fn(mark: ui.Mark) -> Glyph {
    return switch mark {
        case .close: { .{ character = '\u{2715}', ascii = 'x' } };
        case .collapsed, .play: { RIGHT };
        case .expanded: { DOWN };
        case .menu: { .{ character = '\u{2261}', ascii = '=' } };
        case .grip: { .{ character = '\u{25E2}', ascii = '/' } };
        case .add: { .{ character = '+', ascii = '+' } };
        case .split_row: { .{ character = '\u{25EB}', ascii = '|' } };
        case .split_column: { .{ character = '\u{229F}', ascii = '=' } };
        case .maximize: { .{ character = '\u{25A1}', ascii = 'O' } };
        case .restore: { .{ character = '\u{25AB}', ascii = 'o' } };
        case .pause: { .{ character = '\u{2016}', ascii = '"' } };
        case .step_back: { .{ character = '\u{23EE}', ascii = '{' } };
        case .step_forward: { .{ character = '\u{23ED}', ascii = '}' } };
        case .stop: { .{ character = '\u{25A0}', ascii = '#' } };
        case .step_many: { .{ character = '\u{23E9}', ascii = '>' } };
        case .new: { .{ character = '\u{25A1}', ascii = 'n' } };
        case .open: { .{ character = '\u{2197}', ascii = 'o' } };
        case .save: { .{ character = '\u{2193}', ascii = 's' } };
        case .save_as: { .{ character = '\u{21A7}', ascii = 'S' } };
        case .undo: { .{ character = '\u{21B6}', ascii = '<' } };
        case .redo: { .{ character = '\u{21B7}', ascii = '>' } };
    };
};

pub const Options := struct {
    /// One cell in the pixels the layout works in. The height is a whole number of widths, or a padding, which is one
    /// number for both directions, could not be whole cells in both.
    cell: f32x2 = .{ convert.exact(f32, terminal.CELL_WIDTH_PIXELS), convert.exact(f32, terminal.CELL_HEIGHT_PIXELS) };
    /// Only ASCII, for a font without box lines.
    is_ascii: b8 = false;
    memory: *mut arena.Arena = context.allocator;
};

/// One place of the grid, and whether this pass drew there.
const Place := struct {
    cell: terminal.Cell = .{};
    layer: s32 = 0;
    is_written: b8 = false;
    /// The pass laid paper here. Letters without it stand on whatever the terminal shows.
    has_paper: b8 = false;
};

/// A rectangle of cells.
const Area := struct {
    column: s32;
    row: s32;
    columns: s32;
    rows: s32;
};

const WHOLE_GRID: Area = .{
    column = 0,
    row = 0,
    columns = convert.exact(s32, terminal.COLUMNS_MAX),
    rows = convert.exact(s32, terminal.ROWS_MAX),
};

const Area.right := fn(area: Area) -> s32 {
    return area.column + area.columns;
};

const Area.bottom := fn(area: Area) -> s32 {
    return area.row + area.rows;
};

const Area.overlap := fn(area: Area, other: Area) -> Area {
    let column := math.max(area.column, other.column);
    let row := math.max(area.row, other.row);
    return .{
        column,
        row,
        columns = math.max(math.min(area.right(), other.right()) - column, 0),
        rows = math.max(math.min(area.bottom(), other.bottom()) - row, 0),
    };
};

/// How the letters of a widget look: decided once, so its focus, press and fading are the same in all its parts.
const Pen := struct {
    ink: Color;
    attributes: terminal.Attributes = .{};
};

const Pen.colored := fn(pen: Pen, ink: Color) -> Pen {
    return .{ ink, attributes = pen.attributes };
};

const Pen.dimmed := fn(pen: Pen) -> Pen {
    let mut dim := pen;
    dim.attributes.is_dim = true;
    return dim;
};

const Pen.bold := fn(pen: Pen) -> Pen {
    let mut strong := pen;
    strong.attributes.is_bold = true;
    return strong;
};

/// Without the reverse video of focus, for a widget that shows it as a mark. Reversed letters would stripe a row whose
/// cells are written after it.
const Pen.unreversed := fn(pen: Pen) -> Pen {
    let mut plain := pen;
    plain.attributes.is_reversed = false;
    return plain;
};

const NUMBER_CELLS: u64 = 0;
const NUMBER_WIDGETS: u64 = 1;
const NUMBER_COVERED: u64 = 2;

const GRID: live.Kind = .{
    name = "ui cells",
    numbers = .{ .{ name = "cells" }, .{ name = "widgets" }, .{ name = "covered writes" } },
};

/// Why the last pass shows less than was drawn. Counted for a pass, and zero after `reset`.
pub const Statistics := struct {
    widgets: u64 = 0;
    /// Widgets of which no cell lies inside their clip and the grid.
    clipped: u64 = 0;
    /// Cells not written because a higher layer has them.
    covered_cells: u64 = 0;
};

pub const Cells := struct {
    options: Options;
    /// `terminal.COLUMNS_MAX` a row.
    places: Slice(*mut Place);
    /// As far as the pass reached.
    used: terminal.Size = .{ columns = 0, rows = 0 };
    looks: Slice(*mut present.Look);
    depth: u64 = 0;
    /// Of the widget being drawn.
    clip: Area = WHOLE_GRID;
    layer: s32 = 0;
    opacity: f32 = 1.0;
    statistics: Statistics = .{};
    object: live.Object;
};

pub const PRESENTER: present.Presenter(Cells) = .{
    name = "terminal",
    look_build,
    look_use,
    measure,
    advance,
    fit,
    draw,
};

pub const Cells.create := fn(
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Cells, arena.OutOfMemory)
requires options.cell.x > 0.0 and math.floor(options.cell.y / options.cell.x) * options.cell.x == options.cell.y
{
    let places := options.memory.push_slice(Place, terminal.COLUMNS_MAX * terminal.ROWS_MAX, site)!;
    let looks := options.memory.push_uninitialized(present.Look, present.LOOKS_MAX, site)!;
    let object := context.live.open(&GRID, "terminal interface", site);
    context.live.capacity_set(object, NUMBER_CELLS, places.count);
    return .{ options, places, looks, object };
};

#resource.Release
pub const Cells.destroy := fn(cells: *mut Cells) {
    context.live.close(cells.object);
};

/// Forgets the last pass. Call it before each one.
pub const Cells.reset := fn(cells: *mut Cells) {
    // Only what was used, since the rest is blank already.
    for row in 0 .. cells.used.rows {
        let start := row * terminal.COLUMNS_MAX;
        for place in cells.places[start .. start + cells.used.columns] {
            *place = .{};
        }
    }
    cells.used = .{ columns = 0, rows = 0 };
    cells.statistics = .{};
};

pub const Cells.size := fn(cells: *Cells) -> terminal.Size {
    return cells.used;
};

/// `.none` where the pass drew nothing.
pub const Cells.cell := fn(cells: *Cells, column: u64, row: u64) -> ?terminal.Cell {
    if column >= cells.used.columns or row >= cells.used.rows {
        return .none;
    }
    let place := &cells.places[row * terminal.COLUMNS_MAX + column];
    return if place.is_written { .some(place.cell) } else { .none };
};

/// The pixel in the middle of a cell, where a press on that cell lands in the layout.
pub const Cells.point := fn(cells: *Cells, column: u64, row: u64) -> f32x2 {
    let place: f32x2 = .{ convert.round_nearest(f32, column), convert.round_nearest(f32, row) };
    return (place + 0.5) * cells.options.cell;
};

/// Puts what the pass drew into the screen's grid, and leaves every other cell as the program drew it.
@trace("ui.cells.present")
pub const Cells.present := fn(cells: *Cells, screen: *terminal.Terminal) {
    let size := screen.size();
    let columns := math.min(cells.used.columns, size.columns);
    for row in 0 .. math.min(cells.used.rows, size.rows) {
        for column in 0 .. columns {
            let place := &cells.places[row * terminal.COLUMNS_MAX + column];
            if not place.is_written {
                continue;
            }
            let mut cell := place.cell;
            if let .some(under) := screen.cell(column, row) and not place.has_paper {
                cell.paper = under.paper;
            }
            screen.cell_set(column, row, cell);
        }
    }
    context.live.set(cells.object, NUMBER_CELLS, cells.used.columns * cells.used.rows);
    context.live.set(cells.object, NUMBER_WIDGETS, cells.statistics.widgets);
    context.live.set(cells.object, NUMBER_COVERED, cells.statistics.covered_cells);
};

/// The grid as lines without the blanks at their ends, in `memory`.
pub const Cells.text := fn(
    cells: *Cells,
    memory: *mut arena.Arena = context.temporary,
) -> Result(String, arena.OutOfMemory) {
    let mut out := text.Buffer.create(memory);
    for row in 0 .. cells.used.rows {
        let start := row * terminal.COLUMNS_MAX;
        let line := cells.places[start .. start + cells.used.columns];
        let mut end: u64 = 0;
        for column in 0 .. line.count {
            if line[column].cell.character != ' ' or line[column].cell.is_tail {
                end = column + 1;
            }
        }
        for place in line[..end] {
            // The right half of a wide character is a column and no letter.
            if not place.cell.is_tail {
                out.write(place.cell.character)!;
            }
        }
        out.write('\n')!;
    }
    return out.view();
};

// Measuring.

const real := fn(count: s32) -> f32 {
    return convert.round_nearest(f32, count);
};

/// A NaN, which a program's own layout can make, is cell 0.
const whole := fn(value: f32) -> s32 {
    return convert.saturate(s32, math.max(math.min(math.round(value), CELLS_FAR), -CELLS_FAR));
};

const width_of := fn(content: String) -> s32 {
    return convert.saturate(s32, terminal.text_width(content));
};

/// The cells of a widget. A rule thinner than half a cell still takes one, or it would be a hole.
const Cells.area := fn(cells: *Cells, bounds: Rect) -> Area {
    return .{
        column = whole(math.floor(bounds.x / cells.options.cell.x)),
        row = whole(math.floor(bounds.y / cells.options.cell.y)),
        columns = cells.span(bounds.width),
        rows = math.max(whole(bounds.height / cells.options.cell.y), 1),
    };
};

/// The columns `width` pixels take, at least one.
const Cells.span := fn(cells: *Cells, width: f32) -> s32 {
    return math.max(whole(width / cells.options.cell.x), 1);
};

const Cells.look := fn(cells: *Cells) -> *present.Look {
    return &cells.looks[cells.depth];
};

const Cells.padding := fn(cells: *Cells) -> s32 {
    return whole(math.floor(cells.look().padding / cells.options.cell.x));
};

const quantized := fn(value: f32, unit: f32) -> f32 {
    return math.round(value / unit) * unit;
};

/// Every size the layout adds up is whole cells before it sees it. Half a cell a widget would sum to a panel whose edge
/// lies between two rows.
const look_build := fn(cells: *mut Cells, depth: u64, style: *ui.Style, scale: f32) -> present.Look {
    let cell := cells.options.cell;
    let mut look := present.look_scale(style, scale);

    look.margin = quantized(look.margin, cell.y);
    look.spacing = quantized(look.spacing, cell.y);
    // A frame takes a cell, so any padding keeps one: 4 pixels would round to none and put the content on the frame.
    look.padding = if look.padding > 0.0 { math.max(quantized(look.padding, cell.y), cell.y) } else { 0.0 };

    // Off, since half a cell does not exist and a widget that grew by one would push its whole row.
    look.radius = 0.0;
    look.outline = 0.0;
    look.depth = 0.0;
    look.pop = 0.0;
    look.lift = 0.0;
    look.shadow_blur = 0.0;
    look.shadow_drop = 0.0;
    look.blur = 0.0;

    look.focus_bar = cell.x;
    look.rule = cell.y;
    look.tracking = 0.0;
    look.meter_cell = cell.x;
    look.meter_gap = 0.0;
    look.meter_height = cell.y;
    look.heat_height = cell.y;
    look.item_height = math.max(quantized(look.item_height, cell.y), cell.y);
    look.title_bar = cell.y;
    look.title_inset = look.padding;
    look.title_gap = look.spacing;
    look.scroll_gutter = cell;
    look.scroll_step = math.max(quantized(look.scroll_step, cell.y), cell.y);
    for height in &mut look.line_heights {
        *height = cell.y;
    }

    cells.looks[depth] = look;
    return look;
};

const look_use := fn(cells: *mut Cells, depth: u64) {
    assert depth < cells.looks.count;
    cells.depth = depth;
};

/// `.shrink` measures as `.visible` does, since there is one size of letters, and the drawing cuts the line.
const measure := fn(cells: *mut Cells, _: ui.TextRole, content: String, room: f32, overflow: ui.Overflow) -> f32x2 {
    let cell := cells.options.cell;
    let width := real(width_of(content)) * cell.x;
    if overflow != .wrap or room <= 0.0 or width <= room {
        return .{ width, cell.y };
    }
    let columns := math.max(whole(math.floor(room / cell.x)), 1);
    let mut lines: s32 = 0;
    let mut rest := content;
    while rest.count > 0 limit iterations content.count {
        rest = rest[line_cut(rest, columns)..];
        lines += 1;
    }
    return .{ real(columns) * cell.x, real(lines) * cell.y };
};

const advance := fn(cells: *mut Cells, _: ui.TextRole, content: String, bytes: u64) -> f32 {
    return real(width_of(text.truncate(content, bytes))) * cells.options.cell.x;
};

const fit := fn(cells: *mut Cells, _: ui.TextRole, content: String, room: f32) -> u64 {
    return bytes_within(content, whole(math.floor(room / cells.options.cell.x)));
};

/// The bytes of the leading characters that take at most `columns`.
const bytes_within := fn(content: String, columns: s32) -> u64 {
    let mut width: s32 = 0;
    let mut bytes: u64 = 0;
    for character in content {
        width += convert.exact(s32, terminal.character_width(character));
        if width > columns {
            break;
        }
        bytes += text.encode(character).count;
    }
    return bytes;
};

/// Where a wrapped line ends. Lines break at the cell and not at a word. A character wider than the whole line still
/// takes one, or the text would never end.
const line_cut := fn(content: String, columns: s32) -> u64 {
    let bytes := bytes_within(content, columns);
    if bytes > 0 {
        return bytes;
    }
    for character in content {
        return text.encode(character).count;
    }
    return 0;
};

// Writing cells.

const blended := fn(under: terminal.Color, color: Color) -> terminal.Color {
    let base: f32x3 = .{ part(under.red), part(under.green), part(under.blue) };
    let mixed := base + (color.to_vector().xyz - base) * math.max(math.min(color.alpha, 1.0), 0.0);
    return terminal.Color.from_linear(mixed.x, mixed.y, mixed.z);
};

const part := fn(value: u8) -> f32 {
    return f32.(value) / 255.0;
};

const hairline := fn(color: Color) -> Color {
    return present.color_with_alpha(color, math.min(color.alpha * HAIRLINE_GAIN, 1.0));
};

/// The cell a write may have: inside the clip, and with nothing of a higher layer in it. The same layer gives it, since
/// a widget lays its paper first and its letters on it.
const Cells.claim := fn(cells: *mut Cells, column: s32, row: s32) -> ?*mut Place {
    let clip := cells.clip;
    if column < clip.column or row < clip.row or column >= clip.right() or row >= clip.bottom() {
        return .none;
    }
    let across := convert.exact(u64, column);
    let down := convert.exact(u64, row);
    let place := &mut cells.places[down * terminal.COLUMNS_MAX + across];
    if place.is_written and place.layer > cells.layer {
        cells.statistics.covered_cells += 1;
        return .none;
    }
    place.is_written = true;
    place.layer = cells.layer;
    cells.used.columns = math.max(cells.used.columns, across + 1);
    cells.used.rows = math.max(cells.used.rows, down + 1);
    return place;
};

/// Paper over `area`. An opaque one erases what was there; through a translucent one the letters stay and take its
/// colour, which is what makes a scrim one.
/// This and `write` are where every colour fades by the widget's opacity, once.
const Cells.fill := fn(cells: *mut Cells, area: Area, full: Color, pen: Pen) {
    let paper := full.faded(cells.opacity);
    if paper.alpha <= 0.0 {
        return;
    }
    let visible := area.overlap(cells.clip);
    for row in visible.row .. visible.bottom() {
        for column in visible.column .. visible.right() {
            let .some(place) := cells.claim(column, row) else {
                continue;
            };
            let under := place.cell;
            place.has_paper = true;
            place.cell.paper = blended(under.paper, paper);
            if paper.alpha >= 1.0 {
                place.cell.character = ' ';
                place.cell.is_tail = false;
                place.cell.ink = terminal.Color.from_linear(pen.ink.red, pen.ink.green, pen.ink.blue);
                place.cell.attributes = pen.attributes;
            } else {
                place.cell.ink = blended(under.ink, paper);
            }
        }
    }
};

const Cells.write := fn(cells: *mut Cells, column: s32, row: s32, character: char, pen: Pen) {
    let width := terminal.character_width(character);
    let faded := pen.ink.faded(cells.opacity);
    if faded.alpha <= 0.0 or width == 0 {
        return;
    }
    let .some(place) := cells.claim(column, row) else {
        return;
    };
    let ink := blended(place.cell.paper, faded);
    place.cell = .{ character, ink, paper = place.cell.paper, attributes = pen.attributes };
    if width < 2 {
        return;
    }
    // Half a wide character is none, so where its second cell is taken the first is a blank.
    let .some(second) := cells.claim(column + 1, row) else {
        place.cell.character = ' ';
        return;
    };
    second.has_paper = place.has_paper;
    second.cell = place.cell;
    second.cell.character = ' ';
    second.cell.is_tail = true;
};

const Cells.pick := fn(cells: *Cells, glyph: Glyph) -> char {
    return if cells.options.is_ascii { glyph.ascii } else { glyph.character };
};

const Cells.glyph := fn(cells: *mut Cells, column: s32, row: s32, glyph: Glyph, pen: Pen) {
    cells.write(column, row, cells.pick(glyph), pen);
};

/// `glyph` in every cell of `area`.
const Cells.tile := fn(cells: *mut Cells, area: Area, glyph: Glyph, pen: Pen) {
    let visible := area.overlap(cells.clip);
    for row in visible.row .. visible.bottom() {
        for column in visible.column .. visible.right() {
            cells.glyph(column, row, glyph, pen);
        }
    }
};

/// `content` from one cell to the right in at most `room` cells, ending in an ellipsis where it does not fit. Returns
/// the cells it took.
const Cells.line := fn(cells: *mut Cells, column: s32, row: s32, content: String, room: s32, pen: Pen) -> s32 {
    if content.count == 0 or room <= 0 {
        return 0;
    }
    let is_cut := width_of(content) > room;
    let end := bytes_within(content, if is_cut { room - 1 } else { room });
    let mut written: s32 = 0;
    for character in content[..end] {
        // The layout's own ellipsis has to turn ASCII with everything else.
        let shown := if character == ELLIPSIS.character { cells.pick(ELLIPSIS) } else { character };
        cells.write(column + written, row, shown, pen);
        written += convert.exact(s32, terminal.character_width(character));
    }
    if is_cut {
        cells.glyph(column + written, row, ELLIPSIS, pen);
        written += 1;
    }
    return written;
};

const Cells.paragraph := fn(cells: *mut Cells, area: Area, content: String, align: ui.Align, pen: Pen) {
    let mut rest := content;
    for row in area.row .. area.bottom() {
        let line := rest[..line_cut(rest, area.columns)];
        let spare := area.columns - width_of(line);
        let shift := switch align {
            case .start: { 0 };
            case .center: { whole(real(spare) * 0.5) };
            case .end: { spare };
        };
        cells.line(area.column + shift, row, line, area.columns - shift, pen);
        rest = rest[line.count..];
        if rest.count == 0 {
            break;
        }
    }
};

/// The brackets at both ends of `area`, angled where the widget has focus.
const Cells.brackets := fn(cells: *mut Cells, area: Area, is_focused: b8, is_round: b8, pen: Pen) {
    if area.columns < 2 {
        return;
    }
    let (open, close) := if is_focused {
        (FOCUS_OPEN, FOCUS_CLOSE)
    } else if is_round {
        (ROUND_OPEN, ROUND_CLOSE)
    } else {
        (OPEN, CLOSE)
    };
    cells.glyph(area.column, area.row, open, pen);
    cells.glyph(area.right() - 1, area.row, close, pen);
};

// The widgets.

const draw := fn(cells: *mut Cells, widget: *present.WidgetDraw) {
    let style := &cells.look().style;
    let state := &widget.state;
    let area := cells.area(widget.bounds);

    cells.layer = widget.layer;
    cells.clip = if widget.is_unclipped { WHOLE_GRID } else { cells.clip_area(widget.clip) };
    cells.opacity = math.clamp(widget.opacity, 0.0 ..= 1.0);
    cells.statistics.widgets += 1;
    let visible := area.overlap(cells.clip);
    if visible.columns == 0 or visible.rows == 0 or cells.opacity <= 0.0 {
        cells.statistics.clipped += 1;
        return;
    }

    let paper := present.state_color(&style.button, state);
    let pen: Pen = .{
        ink = present.state_color(&style.text, state),
        attributes = .{
            is_reversed = state.is_focused,
            is_underlined = state.is_held,
            // Without colours a letter cannot be half there, so a faded one is dim as well.
            is_dim = state.is_disabled or widget.opacity < 1.0,
        },
    };
    let padding := cells.padding();

    switch &widget.content {
        case .scrim: {
            cells.fill(area, style.scrim, pen);
            for row in visible.row .. visible.bottom() {
                for column in visible.column .. visible.right() {
                    if let .some(place) := cells.claim(column, row) {
                        place.cell.attributes.is_dim = true;
                    }
                }
            }
        };
        // A pattern would be one letter repeated under everything, so the terminal shows its own ground.
        case .page: {
        };
        case .panel(panel): {
            cells.panel_draw(widget, panel, area, pen);
        };
        case .label(label): {
            let colored := pen.colored(widget.color);
            if label.overflow == .wrap and label.room > 0.0 {
                cells.paragraph(area, widget.label, label.align, colored);
            } else {
                cells.line(area.column, area.row, widget.label, area.columns, colored);
            }
        };
        // The browser alone can send a file, so here an upload is a button that opens a picker.
        case .button, .upload(_): {
            cells.fill(area, paper, pen);
            // Brackets around the word and not at both ends of the row, where they would read as a rule.
            let columns := math.min(width_of(widget.label) + 4, area.columns);
            let start := area.column + math.div_truncate(area.columns - columns, 2);
            cells.brackets(.{ column = start, row = area.row, columns, rows = 1 }, state.is_focused, false, pen);
            cells.line(start + 2, area.row, widget.label, math.max(columns - 4, 1), pen);
        };
        case .selectable(choice): {
            cells.fill(area, paper, pen);
            // Rows of a list are marked and not boxed: a box before each is three columns of noise.
            let mark := area.column + padding;
            cells.glyph(mark, area.row, if choice.is_on { CHOSEN } else { OFF }, pen);
            cells.line(mark + 2, area.row, widget.label, area.columns - padding - 2, pen);
        };
        case .toggle(choice): {
            cells.fill(area, paper, pen);
            cells.choice_draw(widget, area, if choice.is_on { ON } else { OFF }, false, pen);
        };
        case .radio(choice): {
            cells.fill(area, paper, pen);
            cells.choice_draw(widget, area, if choice.is_on { DOT } else { OFF }, true, pen);
        };
        case .slider(slider): {
            cells.fill(area, paper, pen);
            cells.line(area.column + padding, area.row, widget.label, area.columns - padding, pen);
            cells.slider_draw(widget, slider, area, pen);
        };
        case .dropdown(dropdown): {
            cells.fill(area, paper, pen);
            cells.line(area.column + padding, area.row, widget.label, area.columns - padding, pen);
            let arrow := area.right() - padding - 1;
            let value := math.max(arrow - 1 - width_of(dropdown.chosen), area.column + padding);
            cells.line(value, area.row, dropdown.chosen, arrow - 1 - value, pen);
            cells.glyph(arrow, area.row, if dropdown.is_open { UP } else { DOWN }, pen);
        };
        case .field(field): {
            cells.fill(area, paper, pen);
            cells.line(area.column + padding, area.row, widget.label, area.columns - padding, pen);
            cells.field_draw(field, state.is_focused, pen);
        };
        case .color_picker(picker): {
            cells.line(area.column + padding, area.row, widget.label, area.columns - padding, pen);
            cells.picker_draw(picker, pen);
            cells.field_draw(&picker.field, state.is_focused, pen);
        };
        case .chart(plot): {
            cells.chart_draw(widget, plot, area, pen);
        };
        case .icon(_): {
            let column := area.column + math.div_truncate(area.columns, 2);
            let row := area.row + math.div_truncate(area.rows, 2);
            cells.glyph(column, row, PICTURE, pen.colored(style.text_dim));
        };
        case .qr(code): {
            cells.qr_draw(*code, widget.label, area, pen);
        };
        case .section(section): {
            cells.fill(area, paper, pen);
            cells.glyph(area.column + padding, area.row, mark_glyph(section.mark), pen);
            cells.line(area.column + padding + 2, area.row, widget.label, area.columns - padding - 2, pen);
        };
        case .chrome(chrome): {
            if chrome.has_body {
                cells.fill(area, paper, pen);
            }
            let column := area.column + math.div_truncate(area.columns, 2);
            let row := area.row + math.div_truncate(area.rows, 2);
            cells.glyph(column, row, mark_glyph(chrome.mark), pen);
        };
        case .grip(grip): {
            let dim := pen.colored(style.text_dim);
            cells.glyph(area.right() - 1, area.bottom() - 1, mark_glyph(grip.mark), dim);
        };
        case .scrollbar(_): {
            cells.tile(area, FULL, pen.colored(style.text_dim));
        };
        case .rule: {
            let is_across := widget.bounds.width >= widget.bounds.height;
            let line := pen.colored(hairline(widget.color));
            cells.tile(area, if is_across { FRAME_ACROSS } else { FRAME_DOWN }, line);
        };
        case .stripe: {
            cells.fill(area, widget.color, pen);
        };
        case .underline(_): {
            cells.underline_draw(area, pen.colored(hairline(widget.color)));
        };
        case .row(row): {
            let plain := pen.unreversed();
            if row.is_on {
                cells.fill(area, present.color_with_alpha(style.accent, style.accent.alpha * CHOSEN_WASH), plain);
            } else if state.is_focused {
                cells.fill(area, style.track, plain);
            }
            if state.is_focused {
                cells.glyph(area.column, area.row, RIGHT, plain);
            }
        };
        case .menu_item(item): {
            cells.menu_item_draw(widget, item, area, pen.unreversed());
        };
        case .radial(radial): {
            cells.radial_draw(widget, radial, area, pen);
        };
        case .header(header): {
            let plain := pen.unreversed();
            if header.is_bare {
                cells.line(area.column, area.row, widget.label, area.columns, plain.colored(widget.color));
            } else {
                let title := plain.colored(style.text.normal).bold();
                cells.write(area.column, area.row, '>', plain.colored(style.text_dim));
                cells.line(area.column + 2, area.row, widget.label, area.columns - 2, title);
                let rule: Area = .{ column = area.column, row = area.bottom() - 1, columns = area.columns, rows = 1 };
                cells.tile(rule, FRAME_ACROSS, plain.colored(hairline(widget.color)));
            }
        };
        case .meter(meter): {
            cells.meter_draw(widget, meter, area, pen.unreversed());
        };
        case .heat(heat): {
            cells.heat_draw(widget, heat, area, pen.unreversed());
        };
        case .pair(pair): {
            let plain := pen.unreversed();
            cells.line(area.column, area.row, widget.label, area.columns, plain.colored(widget.color));
            let row := area.bottom() - 1;
            let written := cells.line(area.column, row, pair.value, area.columns, plain.colored(style.text.normal));
            let unit := plain.colored(style.text_dim);
            cells.line(area.column + written + 1, row, pair.unit, area.columns - written - 1, unit);
        };
        case .segment(segment): {
            // Brackets around the chosen one alone, so the row reads as one switch with one setting.
            let is_chosen := segment.is_on and not state.is_disabled;
            let fill := if is_chosen { paper.mixed(style.accent, ui.CHOSEN_SHARE) } else { paper };
            cells.fill(area, fill, pen);
            if is_chosen {
                cells.brackets(area, state.is_focused, false, pen.colored(style.accent));
            }
            let shift := math.max(math.div_truncate(area.columns - width_of(widget.label), 2), 0);
            cells.line(area.column + shift, area.row, widget.label, math.max(area.columns - 2, 1), pen);
        };
        case .tag(marker): {
            cells.tag_draw(widget, marker, area, pen.unreversed());
        };
    }
};

/// The cells wholly inside. A cell the clip only reaches into is the frame of the panel that clips.
const Cells.clip_area := fn(cells: *Cells, clip: Rect) -> Area {
    let cell := cells.options.cell;
    let column := whole(math.ceil(clip.x / cell.x));
    let row := whole(math.ceil(clip.y / cell.y));
    let inside: Area = .{
        column,
        row,
        columns = math.max(whole(math.floor(clip.far().x / cell.x)) - column, 0),
        rows = math.max(whole(math.floor(clip.far().y / cell.y)) - row, 0),
    };
    return inside.overlap(WHOLE_GRID);
};

const Cells.panel_draw := fn(
    cells: *mut Cells,
    widget: *present.WidgetDraw,
    panel: *present.PanelDraw,
    area: Area,
    pen: Pen,
) {
    let style := &cells.look().style;
    let last_column := area.right() - 1;
    let last_row := area.bottom() - 1;
    if not panel.options.is_frameless {
        // Nothing can be blurred under a cell, so a translucent panel would leave the one below it to be read.
        let paper := panel.options.fill.or(style.panel);
        let line := pen.colored(hairline(style.line));
        cells.fill(area, if paper.alpha > 0.0 { present.color_with_alpha(paper, 1.0) } else { paper }, line);

        let across: Area = .{ column = area.column + 1, row = area.row, columns = area.columns - 2, rows = 1 };
        let down: Area = .{ column = area.column, row = area.row + 1, columns = 1, rows = area.rows - 2 };
        cells.tile(across, FRAME_ACROSS, line);
        cells.tile(.{ column = across.column, row = last_row, columns = across.columns, rows = 1 }, FRAME_ACROSS, line);
        cells.tile(down, FRAME_DOWN, line);
        cells.tile(.{ column = last_column, row = down.row, columns = 1, rows = down.rows }, FRAME_DOWN, line);
        cells.glyph(area.column, area.row, FRAME_TOP_LEFT, line);
        cells.glyph(last_column, area.row, FRAME_TOP_RIGHT, line);
        cells.glyph(area.column, last_row, FRAME_BOTTOM_LEFT, line);
        cells.glyph(last_column, last_row, FRAME_BOTTOM_RIGHT, line);
    }

    // The title lies on the frame between the buttons at its two ends, a blank on both sides of it.
    let left := area.column + cells.span(panel.title_room.x);
    let right := area.right() - cells.span(panel.title_room.y);
    let room := right - left - 2;
    if widget.label.count == 0 or room <= 0 {
        return;
    }
    let title := pen.colored(style.text.normal).bold();
    cells.write(left, area.row, ' ', title);
    let written := cells.line(left + 1, area.row, widget.label, room, title);
    cells.write(left + 1 + written, area.row, ' ', title);
};

const Cells.choice_draw := fn(
    cells: *mut Cells,
    widget: *present.WidgetDraw,
    area: Area,
    mark: Glyph,
    is_round: b8,
    pen: Pen,
) {
    let column := area.column + cells.padding();
    let box: Area = .{ column, row = area.row, columns = 3, rows = 1 };
    cells.brackets(box, widget.state.is_focused, is_round, pen);
    cells.glyph(column + 1, area.row, mark, pen);
    cells.line(column + 4, area.row, widget.label, area.right() - column - 4, pen);
};

const Cells.slider_draw := fn(
    cells: *mut Cells,
    widget: *present.WidgetDraw,
    slider: *present.SliderDraw,
    area: Area,
    pen: Pen,
) {
    let style := &cells.look().style;
    let mut track := cells.area(slider.track);
    track.row = area.row;
    track.rows = 1;
    if track.columns < 3 {
        return;
    }
    cells.brackets(track, widget.state.is_focused, false, pen);
    let room := track.columns - 2;
    let filled := whole(real(room) * math.clamp(slider.share, 0.0 ..= 1.0));
    let accent := if widget.state.is_disabled { style.track } else { style.accent };
    let bar := pen.colored(accent);
    let start := track.column + 1;
    cells.tile(.{ column = start, row = track.row, columns = filled, rows = 1 }, FULL, bar);
    let rest: Area = .{ column = start + filled, row = track.row, columns = room - filled, rows = 1 };
    cells.tile(rest, TRACK, pen.colored(style.text_dim));
};

const Cells.menu_item_draw := fn(
    cells: *mut Cells,
    widget: *present.WidgetDraw,
    item: *present.MenuItemDraw,
    area: Area,
    pen: Pen,
) {
    let padding := cells.padding();
    if item.is_lit or widget.state.is_focused {
        cells.fill(area, cells.look().style.track, pen);
    }
    if widget.state.is_focused {
        cells.glyph(area.column, area.row, RIGHT, pen);
    }
    let mark := area.column + padding;
    if item.is_checked {
        cells.glyph(mark, area.row, ON, pen);
    }
    let hint_width := if item.is_submenu { 1 } else { width_of(item.hint) };
    let hint := area.right() - padding - hint_width;
    cells.line(mark + 2, area.row, widget.label, math.max(hint - 1 - (mark + 2), 1), pen);
    if item.is_submenu {
        cells.glyph(hint, area.row, RIGHT, pen);
    } else {
        cells.line(hint, area.row, item.hint, hint_width, pen);
    }
};

const Cells.field_draw := fn(cells: *mut Cells, field: *present.FieldDraw, is_focused: b8, pen: Pen) {
    let style := &cells.look().style;
    let mut area := cells.area(field.bounds);
    area.rows = 1;
    if area.columns < 3 {
        return;
    }
    cells.fill(area, style.track, pen);
    if let .some(share) := field.fill {
        let mut reached := area;
        reached.columns = whole(real(area.columns) * math.clamp(share, 0.0 ..= 1.0));
        cells.fill(reached, style.selection, pen);
    }
    cells.brackets(area, is_focused, false, pen);

    let room := area.columns - 2;
    let first := area.column + 1;
    // What is composed stands where it will land, so the letters behind the caret make room for it.
    let is_composing := field.is_editing and field.composing.count > 0;
    let shown := if is_composing {
        f"{field.content[..field.caret]}{field.composing}{field.content[field.caret..]}"
    } else {
        field.content
    };
    let composed := field.caret .. field.caret + (if is_composing { field.composing.count } else { 0 });
    let hint := pen.colored(style.text_dim).dimmed();
    let mut unfinished := hint;
    unfinished.attributes.is_underlined = true;
    let shift := whole(math.floor(field.shift / cells.options.cell.x));
    let from := math.min(field.caret, field.anchor);
    let to := math.max(field.caret, field.anchor);
    let mut column := -shift;
    let mut bytes: u64 = 0;
    for character in shown {
        let start := column;
        column += convert.exact(s32, terminal.character_width(character));
        // Flipped and not set, so a selection in a focused row, which is reversed already, still stands out.
        let is_composed := bytes >= composed.start and bytes < composed.end;
        let mut letters := if is_composed { unfinished } else { pen };
        if field.is_editing and not is_composing and bytes >= from and bytes < to {
            letters.attributes.is_reversed = not pen.attributes.is_reversed;
        }
        bytes += text.encode(character).count;
        if column > room {
            break;
        }
        // A wide character half scrolled out is not drawn at all.
        if start >= 0 {
            cells.write(first + start, area.row, character, letters);
        }
    }

    if field.content.count == 0 and field.composing.count == 0 {
        cells.line(first, area.row, field.placeholder, room, hint);
    }
    if not field.is_editing {
        return;
    }
    let caret := width_of(text.truncate(shown, composed.end)) - shift;
    // Behind the last letter of a full field the caret stands on the closing bracket.
    if caret >= 0 and caret <= room {
        if let .some(place) := cells.claim(first + caret, area.row) {
            place.cell.attributes.is_reversed = not place.cell.attributes.is_reversed;
        }
    }
};

/// How far `index` is along `count` cells, `alone` where there is only one.
const share_of := fn(index: s32, count: s32, alone: f32) -> f32 {
    return if count > 1 { real(index) / real(count - 1) } else { alone };
};

/// Where `share` lies in cells from `start`.
const cell_of := fn(start: s32, count: s32, share: f32) -> s32 {
    return start + whole(real(math.max(count - 1, 0)) * share);
};

/// Papers of the colours themselves. Without colour the plane is blank, so the marks are letters.
const Cells.picker_draw := fn(cells: *mut Cells, picker: *present.PickerDraw, pen: Pen) {
    let style := &cells.look().style;
    let hsv := picker.hsv;
    let plane := cells.area(picker.plane);
    for row in 0 .. plane.rows {
        for column in 0 .. plane.columns {
            let shade: Hsv = .{
                hue = hsv.hue,
                saturation = share_of(column, plane.columns, 1.0),
                value = 1.0 - share_of(row, plane.rows, 0.0),
            };
            let place: Area = .{ column = plane.column + column, row = plane.row + row, columns = 1, rows = 1 };
            cells.fill(place, Color.from_hsv(shade), pen);
        }
    }

    let hue := cells.area(picker.hue);
    for row in 0 .. hue.rows {
        let shade: Hsv = .{ hue = share_of(row, hue.rows, 0.0) * HUE_DEGREES, saturation = 1.0, value = 1.0 };
        let place: Area = .{ column = hue.column, row = hue.row + row, columns = hue.columns, rows = 1 };
        cells.fill(place, Color.from_hsv(shade), pen);
    }

    let alpha := cells.area(picker.alpha);
    cells.fill(alpha, style.track, pen);
    for column in 0 .. alpha.columns {
        let place: Area = .{ column = alpha.column + column, row = alpha.row, columns = 1, rows = alpha.rows };
        cells.fill(place, present.color_with_alpha(picker.value, share_of(column, alpha.columns, 1.0)), pen);
    }

    cells.fill(cells.area(picker.swatch), picker.value, pen);

    let mark := pen.colored(style.text.normal);
    let across := cell_of(plane.column, plane.columns, hsv.saturation);
    let down := cell_of(plane.row, plane.rows, 1.0 - hsv.value);
    cells.glyph(across, down, CURSOR, mark);
    cells.glyph(hue.column, cell_of(hue.row, hue.rows, hsv.hue / HUE_DEGREES), RIGHT, mark);
    cells.glyph(cell_of(alpha.column, alpha.columns, hsv.alpha), alpha.row, UP, mark);
};

/// A module is a column wide and half a row high, which makes it square, and in ASCII two columns and a row, since no
/// character there has two halves. Every module is as large as the others, or no camera reads the code, and where that
/// does not fit the label stands in its place.
const Cells.qr_draw := fn(cells: *mut Cells, code: *qr.Code, label: String, area: Area, pen: Pen) {
    let is_ascii := cells.options.is_ascii;
    let modules := convert.exact(s32, code.size + 2 * qr.QUIET_ZONE);
    let wide: s32 = if is_ascii { 2 } else { 1 };
    // Rows in halves, where a character has them.
    let halves: s32 = if is_ascii { 1 } else { 2 };
    let scale := math.min(area.columns / (modules * wide), area.rows * halves / modules);
    if scale < 1 {
        cells.paragraph(area, label, .start, pen);
        return;
    }
    let columns := modules * wide * scale;
    let rows := (modules * scale + halves - 1) / halves;
    let left := area.column + (area.columns - columns) / 2;
    let top := area.row + (area.rows - rows) / 2;
    for row in 0 .. rows {
        let upper := convert.exact(u32, row * halves / scale);
        let lower := convert.exact(u32, (row * halves + halves - 1) / scale);
        for column in 0 .. columns {
            let .some(module) := cells.claim(left + column, top + row) else {
                continue;
            };
            let x := convert.exact(u32, column / (wide * scale));
            module.has_paper = true;
            module.cell = .{
                character = if is_ascii { ' ' } else { HALF_UPPER },
                ink = module_color(code, x, upper),
                paper = module_color(code, x, lower),
                attributes = pen.attributes,
            };
        }
    }
};

/// Black on white whatever the theme, since many readers refuse a light code on a dark ground.
const module_color := fn(code: *qr.Code, x: u32, y: u32) -> terminal.Color {
    let first: u32 = qr.QUIET_ZONE;
    let is_inside := x >= first and y >= first and x < code.size + first and y < code.size + first;
    if is_inside and code.is_dark(x - first, y - first) {
        return .{};
    }
    return .{ red = 255, green = 255, blue = 255 };
};

const Cells.underline_draw := fn(cells: *mut Cells, area: Area, pen: Pen) {
    let row: Area = .{ column = area.column, row = area.row, columns = area.columns, rows = 1 };
    let line := row.overlap(cells.clip);
    if line.rows == 0 {
        return;
    }
    let mut is_on_text := false;
    for column in line.column .. line.right() {
        let index := convert.exact(u64, line.row) * terminal.COLUMNS_MAX + convert.exact(u64, column);
        let place := &cells.places[index];
        is_on_text = is_on_text or (place.is_written and place.cell.character != ' ');
    }
    if not is_on_text {
        cells.tile(line, UNDERLINE, pen);
        return;
    }
    // A tab one row tall has no row for its mark, so its letters are underlined.
    for column in line.column .. line.right() {
        if let .some(place) := cells.claim(column, line.row) {
            place.cell.attributes.is_underlined = true;
        }
    }
};

/// A wheel of words in cells is scattered letters, so a terminal shows the list that it is.
const Cells.radial_draw := fn(
    cells: *mut Cells,
    widget: *present.WidgetDraw,
    radial: *present.RadialDraw,
    area: Area,
    pen: Pen,
) {
    let style := &cells.look().style;
    let padding := cells.padding();
    let rows := math.min(convert.saturate(s32, radial.items.count), area.rows);
    let first := area.row + math.div_truncate(area.rows - rows, 2);
    let list: Area = .{ column = area.column, row = first, columns = area.columns, rows };
    cells.fill(list, style.panel, pen);
    for index in 0 .. convert.exact(u64, rows) {
        let row := first + convert.exact(s32, index);
        let is_lit := radial.lit.or(radial.items.count) == index;
        let mut letters := pen;
        letters.attributes.is_reversed = is_lit or pen.attributes.is_reversed;
        cells.glyph(list.column + padding, row, if is_lit { CHOSEN } else { OFF }, letters);
        cells.line(list.column + padding + 2, row, radial.items[index], list.columns - padding - 2, letters);
    }
};

const Cells.meter_draw := fn(
    cells: *mut Cells,
    widget: *present.WidgetDraw,
    meter: *present.MeterDraw,
    area: Area,
    pen: Pen,
) {
    let style := &cells.look().style;
    let written := cells.line(area.column, area.row, widget.label, area.columns, pen.colored(widget.color));
    let width := width_of(meter.value);
    if written + 1 + width <= area.columns {
        cells.line(area.right() - width, area.row, meter.value, width, pen.colored(style.text_dim));
    }

    let bar := cells.area(meter.bar);
    let head := widget.color.mixed(WHITE, readout.METER_HEAD_SHARE);
    // The colour of a rule over the panel, made opaque, since a letter's own cell has no share of the paper under it.
    let line := present.color_with_alpha(style.line, 1.0);
    let ghost := present.color_with_alpha(style.panel.mixed(line, style.line.alpha), 1.0);
    for index in 0 .. math.min(meter.cells, convert.exact(u64, bar.columns)) {
        let color := if index + 1 == meter.filled {
            head
        } else if index < meter.filled {
            widget.color
        } else {
            ghost
        };
        cells.glyph(bar.column + convert.exact(s32, index), bar.row, SEGMENT, pen.colored(color));
    }
};

const Cells.heat_draw := fn(
    cells: *mut Cells,
    widget: *present.WidgetDraw,
    heat: *present.HeatDraw,
    area: Area,
    pen: Pen,
) {
    let style := &cells.look().style;
    let caption := pen.colored(widget.color);
    cells.write(area.column, area.row, '>', caption);
    cells.line(area.column + 2, area.row, widget.label, area.columns - 2, caption);
    let strip := cells.area(heat.strip);
    let columns := convert.exact(u64, strip.columns);
    let used := math.min(heat.samples.count, columns);
    for column in 0 .. columns {
        let color := if used > 0 {
            readout.heat_color(style, heat.tone, readout.heat_share(heat, column * used / columns, used))
        } else {
            style.track
        };
        cells.glyph(strip.column + convert.exact(s32, column), strip.row, FULL, pen.colored(color));
    }
};

const Cells.tag_draw := fn(
    cells: *mut Cells,
    widget: *present.WidgetDraw,
    marker: *present.TagDraw,
    area: Area,
    pen: Pen,
) {
    let words := pen.colored(widget.color);
    let tone := pen.colored(marker.tone);
    let end := area.right();
    let mut column := area.column;
    if marker.shape == .chip {
        let paper := cells.look().style.button.normal.mixed(marker.tone, readout.TAG_WASH);
        cells.fill(area, present.color_with_alpha(paper, 1.0), words);
    }
    if marker.shape == .pill {
        cells.glyph(column, area.row, ROUND_OPEN, tone);
        column += 1;
    }
    if marker.has_dot and column < end {
        cells.glyph(column, area.row, DOT, tone);
        column += 2;
    }
    column += cells.line(column, area.row, widget.label, end - column, words);
    if marker.shape == .pill and column < end {
        cells.glyph(column, area.row, ROUND_CLOSE, tone);
    }
};

// Charts.

const Cells.chart_draw := fn(
    cells: *mut Cells,
    widget: *present.WidgetDraw,
    plot: *present.ChartDraw,
    area: Area,
    pen: Pen,
) {
    let style := &cells.look().style;
    let frame := plot.frame;
    cells.fill(area, style.track, pen.colored(widget.color));

    // The first point on the first column and the last on the last.
    let columns: Rect = .{ x = real(area.column), width = real(math.max(area.columns - 1, 1)), height = 1.0 };
    if let .some(hover) := frame.hover {
        let column := whole(frame.x_at(columns, hover.x));
        let guide: Area = .{ column, row = area.row, columns = 1, rows = area.rows };
        cells.tile(guide.overlap(area), FRAME_DOWN, pen.colored(style.text_dim));
    }

    for index in 0 .. plot.chart.series.count {
        let series := &plot.chart.series[index];
        let points := series.recent();
        let color := pen.colored(frame.colors[index]);
        switch series.kind {
            case .line: {
                cells.chart_line(frame, series, points, area, color);
            };
            case .bar: {
                cells.chart_bars(frame, index, points, area, columns, color);
            };
            case .scatter: {
                for point in 0 .. points.values.count {
                    let x := points.x(point);
                    if math.is_finite(points.values[point]) and frame.holds(x) {
                        let column := whole(frame.x_at(columns, x));
                        cells.chart_mark(area, column, eighths_of(frame, area, points.values[point]), color);
                    }
                }
            };
        }
    }
};

/// The points at either side of a column, on a walk from left to right. A point without a place is passed over.
const Neighbours := struct {
    next: u64 = 0;
    before: ?u64 = .none;
};

/// Whether `x` lies on a point or between two: `next` is then at `x` or after it.
const Neighbours.advance := fn(around: *mut Neighbours, points: *chart.Points, x: f64) -> b8 {
    while around.next < points.values.count limit iterations points.values.count {
        let place := points.x(around.next);
        if math.is_finite(place) {
            if place >= x {
                return around.before is .some(_) or place == x;
            }
            around.before = .some(around.next);
        }
        around.next += 1;
    }
    return false;
};

/// How many eighths of a cell above the floor of `area` a value stands.
const eighths_of := fn(frame: *chart.Frame, area: Area, value: f32) -> s32 {
    return whole(frame.y_share(value) * real(area.rows * EIGHTHS));
};

/// The x of a column of the plot.
const column_x := fn(frame: *chart.Frame, area: Area, column: s32) -> f64 {
    let share := f64.(column - area.column) / f64.(math.max(area.columns - 1, 1));
    return frame.x_low + share * (frame.x_high - frame.x_low);
};

/// A line has a value in every column, between its two neighbours where they are further apart than a column, so it
/// stays joined however few points there are.
const Cells.chart_line := fn(
    cells: *mut Cells,
    frame: *chart.Frame,
    series: *chart.Series,
    points: chart.Points,
    area: Area,
    pen: Pen,
) {
    let wash := pen.colored(cells.look().style.track.mixed(pen.ink, chart.FILL_SHARE));
    let floor := eighths_of(frame, area, frame.y_low);
    let span := (frame.x_high - frame.x_low) / f64.(math.max(area.columns - 1, 1));
    let mut around: Neighbours = .{};
    for column in area.column .. area.right() {
        let x := column_x(frame, area, column);
        if not around.advance(&points, x) {
            continue;
        }
        let mut value := points.values[around.next];
        if let .some(before) := around.before and points.x(around.next) > x {
            let apart := points.x(around.next) - points.x(before);
            if apart > span {
                let share := convert.round_nearest(f32, (x - points.x(before)) / apart);
                value = points.values[before] + (value - points.values[before]) * share;
            }
        }
        // Beside a value that is none there is no line either, `Series.values`.
        if not math.is_finite(value) {
            continue;
        }
        let top := eighths_of(frame, area, value);
        if series.is_filled {
            cells.chart_bar(area, column, floor, top, wash);
        }
        cells.chart_mark(area, column, top, pen);
    }
};

const Cells.chart_bars := fn(
    cells: *mut Cells,
    frame: *chart.Frame,
    series: u64,
    points: chart.Points,
    area: Area,
    columns: Rect,
    pen: Pen,
) {
    let width := frame.bar_width(columns);
    let floor := eighths_of(frame, area, frame.bar_floor);
    if width < 1.0 {
        // Bars thinner than a column would pile into it and show the tallest, so each column shows the one it lands on.
        let mut around: Neighbours = .{};
        for column in area.column .. area.right() {
            let x := column_x(frame, area, column);
            if around.advance(&points, x) and math.is_finite(points.values[around.next]) {
                cells.chart_bar(area, column, floor, eighths_of(frame, area, points.values[around.next]), pen);
            }
        }
        return;
    }
    let offset := frame.bar_offset(columns, series);
    for index in 0 .. points.values.count {
        let x := points.x(index);
        if not math.is_finite(points.values[index]) or not frame.holds(x) {
            continue;
        }
        let start := whole(frame.x_at(columns, x) + offset);
        let bar: Area = .{ column = start, row = area.row, columns = whole(width), rows = area.rows };
        let shown := bar.overlap(area);
        for column in shown.column .. shown.right() {
            cells.chart_bar(area, column, floor, eighths_of(frame, area, points.values[index]), pen);
        }
    }
};

const Cells.chart_mark := fn(cells: *mut Cells, area: Area, column: s32, eighths: s32, pen: Pen) {
    let row := area.bottom() - 1 - math.div_truncate(eighths, EIGHTHS);
    cells.glyph(column, math.max(row, area.row), DOT, pen);
};

const Cells.chart_bar := fn(cells: *mut Cells, area: Area, column: s32, from: s32, to: s32, pen: Pen) {
    let low := math.min(from, to);
    let high := math.max(from, to);
    for level in math.div_truncate(low, EIGHTHS) .. area.rows {
        let covered := math.min(high - level * EIGHTHS, EIGHTHS);
        if covered <= 0 {
            break;
        }
        // A bar that hangs below its floor ends inside a cell from above, for which there is no character.
        let glyph := if to < from { BLOCKS[EIGHTHS - 1] } else { BLOCKS[covered - 1] };
        cells.glyph(column, area.bottom() - 1 - level, glyph, pen);
    }
};
