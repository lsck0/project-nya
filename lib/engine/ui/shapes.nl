//! The presenter for a window: widgets as shapes, pictures and letters, through `engine/render2d` alone.
//!
//! ```nya
//! const PANEL := asset.image("panel.png");
//!
//! let mut painter := shapes.Painter.create(view, &mut assets)!;
//! defer painter.destroy();
//! painter.picture_open(PANEL)!;
//! let mut interface := ui.Interface(shapes.Painter, shapes.PRESENTER).create(&mut painter);
//! // once per frame
//! painter.reset();
//! menu(&mut interface);
//! ```
//!
//! A style names its pictures by path. One that `picture_open` was given comes with the program; any other path is opened
//! as a file when a widget first needs it. Until a picture is there the flat shape stands in for a skin, and nothing for
//! an icon.
//!
//! What was drawn short of whole in the last pass, and why, is `misses()`: a widget outside its clip, a font still
//! loading, a picture that failed. The counts of every outcome are `statistics`, and both stand in `context.live` as
//! `ui shapes`. What it draws with is `engine/ui/painter`, for a program that draws a widget of its own.
//!
//! Everything drawn lands in the window's 2D layers above the one that was set when the interface began, clipped as the
//! widget says, and the layer and the clip of the program are put back after each widget. So a program draws shapes of
//! its own between two widgets with `render2d` on the same window. After a hot reload the state stays as it is: fonts are
//! looked up by name in every pass, and a changed picture replaces the old one once it is loaded.
scope shapes;

const chart := scope "engine/ui/desktop/chart";
const convert := scope "std/convert";
const math := scope "std/math";
const present := scope "engine/ui/present";
const qr := scope "std/qr";
const radial := scope "engine/ui/game/radial";
const readout := scope "engine/ui/game/readout";
const render2d := scope "engine/render2d";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{
    advance,
    align_share,
    fit,
    look_build,
    look_use,
    measure,
    skin_path,
    tracked_width,
} := scope "engine/ui/painter";

pub const .{ Miss, Options, Outcome, Painter, Reading, ReadingFace, Statistics } := scope "engine/ui/painter";
const .{ BLACK, Color, Hsv, TRANSPARENT, WHITE } := scope "std/color";
const .{ Rect } := scope "std/rect";

/// How often a shaking letter turns round in a second, and the longest label shaken letter by letter.
const SHAKE_TURNS: f32 = 9.0;
const SHAKE_BYTES_MAX: u64 = 128;

/// The longest title that is spread over a status panel's bar.
const TITLE_BYTES_MAX: u64 = 63;

/// A scrollbar's thumb while nobody holds it.
const THUMB_ALPHA: f32 = 0.55;

/// Of a chosen segment's outline.
const RING_ALPHA: f32 = 0.85;

/// Seconds a caret is shown, and then hidden.
const CARET_BLINK: f64 = 0.5;

/// Of a row's height, the slot of a menu item's check.
const MENU_MARK_SHARE: f32 = 0.4;

/// At scale 1, so that a mistyped tile cannot ask for a picture per pixel.
const PAGE_TILE_MIN: f32 = 16.0;

const HUE_DEGREES: f32 = 360.0;
const HUE_BANDS: u64 = 6;

pub const PRESENTER: present.Presenter(Painter) = .{
    name = "shapes",
    has_visual_order = true,
    can_mirror = true,
    look_build,
    look_use,
    measure,
    advance,
    fit,
    draw,
};

// The widgets.

/// Draws one widget as this presenter does, also for a presenter that draws only some of its own.
pub const draw := fn(painter: *mut Painter, widget: *present.WidgetDraw) {
    if painter.widget_begin(widget) {
        widget_draw(painter, widget);
        painter.widget_end(widget);
    }
};

const widget_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw) {
    let look := painter.look();
    let style := &look.style;
    let state := &widget.state;
    let bounds := widget.bounds;

    switch &widget.content {
        case .scrim: {
            // Blurred before it is dimmed, so the page reads as frosted glass and not as a dark smear.
            if look.blur > 0.0 {
                render2d.backdrop_blur(painter.view, painter.place(bounds), look.blur);
            }
            painter.fill(bounds, style.scrim);
        };
        case .page: {
            page_draw(painter, bounds);
        };
        case .panel(panel): {
            panel_draw(painter, widget, panel);
        };
        case .label(label): {
            label_draw(painter, widget, label);
        };
        // The browser alone can send a file, so here an upload is a button that opens a picker.
        case .button, .upload(_): {
            let body := painter.body(bounds);
            painter.line(widget.role, widget.label, body, .center, painter.state_color(&style.text));
        };
        case .selectable(choice): {
            selectable_draw(painter, widget, choice);
        };
        case .toggle(choice): {
            toggle_draw(painter, widget, choice);
        };
        case .slider(slider): {
            slider_draw(painter, widget, slider);
        };
        case .radio(choice): {
            let body := painter.body(bounds);
            let color := painter.state_color(&style.text);
            let ring := math.round(painter.row_height(widget.role) * 0.22);
            let center: f32x2 = .{ body.x + look.padding + ring, body.y + math.round(body.height * 0.5) };
            painter.circle(center, ring, color);
            painter.circle(center, math.max(ring - painter.stroke(2.0), 0.0), style.track);
            if choice.is_on {
                let dot := if state.is_disabled { style.text.disabled } else { style.accent };
                painter.circle(center, math.round(ring * 0.5), dot);
            }
            painter.label_line(widget, body, body.x + ring * 2.0 + look.padding * 2.0, color);
        };
        case .dropdown(dropdown): {
            dropdown_draw(painter, widget, dropdown);
        };
        case .field(field): {
            let body := painter.body(bounds);
            field_draw(painter, widget, field, .{ body.x - bounds.x, body.y - bounds.y });
            painter.label_line(widget, body, body.x + look.padding, painter.state_color(&style.text));
        };
        case .color_picker(picker): {
            picker_draw(painter, widget, picker);
        };
        case .chart(plot): {
            chart_draw(painter, plot, bounds);
        };
        case .icon(icon): {
            icon_draw(painter, *icon, bounds, if state.is_disabled { style.text.disabled } else { style.text.normal });
        };
        case .qr(code): {
            qr_draw(painter, *code, bounds);
        };
        case .section(section): {
            let body := painter.body(bounds);
            let color := painter.state_color(&style.text);
            let side := math.round(look.line_height(widget.role) * 0.4);
            let chevron: Rect = .{
                x = body.x + look.padding,
                y = math.round(body.y + (body.height - side) * 0.5),
                width = side,
                height = side,
            };
            painter.mark(section.mark, chevron, if state.is_disabled { color } else { style.text_dim });
            painter.label_line(widget, body, body.x + look.padding * 2.0 + side, color);
        };
        case .chrome(chrome): {
            // The button that is pressed is the whole square and the paper smaller, or the bar would be a row of slabs.
            let seat := present.inset(bounds, math.round(bounds.height * 0.16));
            let body := if chrome.has_body { painter.body(seat) } else { seat };
            // The focused colour is for letters on the button's paper, so a mark without any keeps the normal one.
            let color := if chrome.has_body {
                painter.state_color(&style.text)
            } else if state.is_disabled {
                style.text.disabled
            } else {
                style.text.normal
            };
            painter.mark(chrome.mark, present.inset(body, math.round(body.height * 0.2)), color);
        };
        case .grip(grip): {
            painter.mark(grip.mark, bounds, style.text_dim);
        };
        case .scrollbar(_): {
            let alpha := if state.is_held { 1.0 } else { THUMB_ALPHA };
            let thumb := present.color_with_alpha(style.text_dim, style.text_dim.alpha * alpha);
            painter.fill(bounds, thumb, math.min(bounds.width, bounds.height) * 0.5);
        };
        case .underline(underline): {
            let row := underline.separated_row.or(.{});
            if row.width <= 0.0 or not painter.skin_draw(&style.separator_skin, row, widget.color) {
                painter.fill(bounds, widget.color);
            }
        };
        case .rule, .stripe: {
            painter.fill(bounds, widget.color);
        };
        case .row(row): {
            // Focus and the chosen one differ in colour, and focus has an edge, so it reads on the chosen row as well.
            let wash := if row.is_on {
                present.color_with_alpha(style.accent, style.accent.alpha * ui.CHOSEN_SHARE)
            } else {
                present.color_with_alpha(style.text.normal, present.ROW_HOVER_ALPHA * state.focus)
            };
            if wash.alpha > 0.0 {
                painter.fill(bounds, wash);
            }
            if state.is_focused {
                let mut edge := bounds;
                edge.width = painter.pixels(3.0);
                painter.fill(edge, style.accent);
            }
        };
        case .menu_item(item): {
            menu_item_draw(painter, widget, item);
        };
        case .radial(wheel): {
            radial_draw(painter, widget, wheel);
        };
        case .header(header): {
            if header.is_bare {
                painter.tracked(widget.role, widget.label, .{ bounds.x, bounds.y }, widget.color);
            } else {
                // The chevron only says that a section begins, so it is dim and the words are not.
                chevron_line(painter, widget, .{ bounds.x, bounds.y }, style.text_dim, style.text.normal);
                let mut rule := bounds;
                rule.y = bounds.far().y - look.rule;
                rule.height = look.rule;
                painter.fill(rule, widget.color);
            }
        };
        case .meter(meter): {
            meter_draw(painter, widget, meter);
        };
        case .heat(heat): {
            heat_draw(painter, widget, heat);
        };
        case .pair(pair): {
            pair_draw(painter, widget, pair);
        };
        case .segment(segment): {
            segment_draw(painter, widget, segment);
        };
        case .tag(marker): {
            tag_draw(painter, widget, marker);
        };
    }
};

/// The style's wallpaper in whole tiles from the corner on, the last ones cut by the window's edge.
const page_draw := fn(painter: *mut Painter, bounds: Rect) {
    let look := painter.look();
    let path := look.style.page;
    if path.count == 0 {
        return;
    }
    let .some(picture) := painter.picture(path, convert.saturate(u32, look.page_tile)) else {
        return;
    };
    let size := picture.size;
    if size.x <= 0.0 or size.y <= 0.0 {
        painter.miss(.no_room);
        return;
    }
    let least := math.max(painter.pixels(PAGE_TILE_MIN), 1.0);
    // Neither side is under the least, or a texture that is a thin strip would be drawn a thousand times over.
    let wanted := if look.page_tile > 0.0 { look.page_tile } else { size.x };
    let tile := math.round(math.max(math.max(wanted, least), least * (size.x / size.y)));
    let height := math.max(math.round(tile * (size.y / size.x)), 1.0);
    // Whole tiles from the corner on, the last ones cut by the window's edge: one quad whose texture repeats over them.
    let columns := math.ceil(bounds.width / tile);
    let rows := math.ceil(bounds.height / height);
    if not (columns >= 1.0 and rows >= 1.0) {
        return;
    }
    let covered: Rect = .{ x = bounds.x, y = bounds.y, width = columns * tile, height = rows * height };
    painter.picture_repeat(picture, covered, .{ columns, rows }, look.style.page_tint.or(WHITE));
};

const panel_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, panel: *present.PanelDraw) {
    let look := painter.look();
    let style := &look.style;
    let bounds := widget.bounds;

    if not panel.options.is_frameless {
        let mut paper := panel.options.fill.or(style.panel);
        // Translucent over a scene is glass, but over other widgets it shows their letters.
        if panel.is_floating {
            paper.alpha = 1.0;
        }
        painter.shadow(bounds);
        painter.ledge(bounds);
        if not painter.skin_draw(&style.panel_skin, bounds, paper) {
            painter.surface(bounds, paper);
        }
        if look.outline > 0.0 {
            painter.outline(bounds, style.ink, look.radius, look.outline);
        } else {
            // A translucent panel would lose its shape over a busy scene.
            painter.outline(bounds, style.line, look.radius, painter.stroke(1.0));
        }
    }
    if widget.label.count == 0 {
        return;
    }

    // Between the buttons and not across the whole bar, where a long title would slide under them.
    let left := bounds.x + panel.inset.x + panel.title_room.x;
    let right := bounds.far().x - panel.inset.x - panel.title_room.y;
    let room := math.max(right - left, 0.0);
    if not title_spread(painter, widget, panel, left, room) {
        let fitting := painter.fitting(.title, widget.label, room, .shrink);
        let x := math.max(math.round(left + (room - fitting.width) * 0.5), left);
        let y := title_y(widget, panel, fitting.font);
        if look.depth > 0.0 {
            painter.letters(fitting.font, widget.label, .{ x, y + math.round(look.depth * 0.5) }, style.ink);
        }
        painter.letters(fitting.font, widget.label, .{ x, y }, style.text.normal);
    }

    if panel.bar > 0.0 and not panel.options.is_frameless {
        // Halfway into the gap the layout leaves under the bar, so the bar reads as chrome and not as the first row.
        let height := painter.stroke(1.0);
        let gap := math.floor((look.title_gap - height) * 0.5);
        let y := bounds.y + panel.inset.y + panel.bar + gap;
        painter.fill(.{ x = bounds.x, y, width = bounds.width, height }, style.line);
    }
};

/// The top of a title in the middle of its bar, or at the panel's inset where there is none.
const title_y := fn(widget: *present.WidgetDraw, panel: *present.PanelDraw, font: render2d.Font) -> f32 {
    let top := widget.bounds.y + panel.inset.y;
    return if panel.bar > 0.0 { top + math.round((panel.bar - math.ceil(font.line_height())) * 0.5) } else { top };
};

/// A title as a status panel has it, `> TITLE` with its letters apart. False, with nothing drawn, for one too long for
/// that and for a title face of its own, such as a game's wordmark, which is drawn as it was designed.
const title_spread := fn(
    painter: *mut Painter,
    widget: *present.WidgetDraw,
    panel: *present.PanelDraw,
    left: f32,
    room: f32,
) -> b8 {
    let font := painter.font(.title);
    if font.face != painter.font(.body).face or widget.label.count > TITLE_BYTES_MAX {
        return false;
    }
    // The capitals are needed for this one draw: they go back as the title is drawn, so no frame leaves one behind.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let .value(title) := text.to_upper(context.temporary, widget.label) else {
        return false;
    };
    let style := &painter.look().style;
    let tracking := painter.look().tracking;
    let chevron := tracked_width(font, ">", tracking) + tracking + font.width(" ");
    if chevron + tracked_width(font, title, tracking) > room {
        return false;
    }
    let y := title_y(widget, panel, font);
    painter.tracked(.title, ">", .{ left, y }, style.text_dim);
    painter.tracked(.title, title, .{ left + chevron, y }, style.text.normal);
    return true;
};

const label_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, label: *present.LabelDraw) {
    let bounds := widget.bounds;
    let fitting := painter.fitting(widget.role, widget.label, label.room, label.overflow);
    let font := fitting.font;
    if label.overflow == .wrap and label.room > 0.0 and fitting.width > label.room {
        // Broken at the room it was measured in and not at its box, which is as wide as the widest line came to: a
        // second break at that width would split a long word anew, and the box would cut off what moved.
        let x := math.round(bounds.x + (bounds.width - label.room) * align_share(label.align));
        painter.words(font, widget.label, .{ x, bounds.y }, label.room, label.align, widget.color);
        return;
    }

    let mut at: f32x2 = .{ bounds.x, bounds.y };
    if font.size != painter.font(widget.role).size {
        at.y = math.round(bounds.y + (painter.look().line_height(widget.role) - font.line_height()) * 0.5);
    }
    at.x += math.round(math.max(bounds.width - fitting.width, 0.0) * align_share(label.align));

    // Letter by letter only as laid out, since mirroring turns the box of each and would reverse the word.
    if label.shake > 0.0 and painter.mirror <= 0.0 and widget.label.count < SHAKE_BYTES_MAX {
        label_shaken(painter, widget, label, font, at);
    } else {
        painter.words(font, widget.label, at, 0.0, .start, widget.color);
    }
};

/// Each letter at its place in the whole line and a little beside it. Letters that join or stand on one another shake as
/// one.
const label_shaken := fn(
    painter: *mut Painter,
    widget: *present.WidgetDraw,
    label: *present.LabelDraw,
    font: render2d.Font,
    at: f32x2,
) {
    let turn := label.shake_time * SHAKE_TURNS * math.tau;
    // Seeded by where the word stands and by the letter's place in it, so no two letters move together.
    let mut seed := widget.bounds.x * 0.013 + widget.bounds.y * 0.029;
    let is_whole := not present.can_spread(widget.label);
    let mut start: u64 = 0;
    for character in widget.label {
        if start == widget.label.count {
            break;
        }
        let end := if is_whole { widget.label.count } else { start + text.encode(character).count };
        let place := at.x + font.advance(widget.label, start);
        let across := math.round(math.sin(turn + seed * 5.1) * label.shake);
        let down := math.round(math.cos(turn * 1.3 + seed * 3.7) * label.shake);
        painter.words(font, widget.label[start .. end], .{ place + across, at.y + down }, 0.0, .start, widget.color);
        seed += 1.618;
        start = end;
    }
};

/// An item of a list and no button: without paper at rest, washed as focus comes, the chosen one in the accent. A style
/// with a skin for buttons keeps it.
const selectable_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, choice: *present.ChoiceDraw) {
    let look := painter.look();
    let style := &look.style;
    let state := &widget.state;
    let is_chosen := choice.is_on and not state.is_disabled;
    let mut body := widget.bounds;

    if skin_path(style, &style.button_skin.normal).count > 0 {
        body = painter.body(body);
        if is_chosen {
            let wash := present.color_with_alpha(style.accent, style.accent.alpha * ui.CHOSEN_SHARE);
            painter.fill(body, wash, look.radius);
        }
    } else {
        let rest := if is_chosen {
            style.button.normal.mixed(style.accent, ui.CHOSEN_SHARE)
        } else {
            style.button.focused
        };
        let mut paper := rest.mixed(style.button.pressed, state.press);
        if not is_chosen {
            paper.alpha *= math.max(state.focus, state.press);
        }
        if paper.alpha > 0.0 {
            painter.fill(body, paper, look.radius);
        }
        // A tab has an underline for it.
        if is_chosen and not choice.is_tab {
            let mut bar := body;
            bar.width = look.focus_bar;
            painter.fill(bar, style.accent);
        }
    }

    let color := if is_chosen { style.text.focused } else { painter.state_color(&style.text) };
    let mut words := present.inset(body, look.padding);
    words.y = body.y;
    words.height = body.height;
    painter.line(widget.role, widget.label, words, if choice.is_tab { .center } else { .start }, color);
};

const toggle_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, choice: *present.ChoiceDraw) {
    let look := painter.look();
    let style := &look.style;
    let body := painter.body(widget.bounds);
    let color := painter.state_color(&style.text);
    let height := math.round(painter.row_height(widget.role) * 0.5);
    let y := math.round(body.y + (body.height - height) * 0.5);
    let ground := if choice.is_on and not widget.state.is_disabled { style.accent } else { style.track };

    if choice.is_box {
        let square: Rect = .{ x = body.x + look.padding, y, width = height, height };
        painter.track(square, math.round(height * 0.2), ground);
        if choice.is_on {
            let mut tick: f32x2[3] = .{
                .{ square.x + height * 0.22, y + height * 0.52 },
                .{ square.x + height * 0.42, y + height * 0.72 },
                .{ square.x + height * 0.78, y + height * 0.30 },
            };
            let ink := if widget.state.is_disabled { style.text.disabled } else { color_over(style.accent) };
            painter.polyline(tick[..], painter.stroke(2.0), ink);
        }
        painter.label_line(widget, body, square.far().x + look.padding, color);
        return;
    }

    let width := math.round(height * 1.8);
    let pill: Rect = .{ x = body.far().x - look.padding - width, y, width, height };
    let half := height * 0.5;
    painter.track(pill, half, ground);
    let radius := math.max(half - math.max(look.outline, painter.pixels(2.0)), 0.0);
    let center: f32x2 = .{ if choice.is_on { pill.far().x - half } else { pill.x + half }, y + half };
    painter.knob(center, radius, 0.0, color);
    // The letters after every shape, so the painter of a whole menu can share one draw call.
    painter.label_line(widget, body, body.x + look.padding, color);
};

/// White or black, whichever reads better on `paper`.
const color_over := fn(paper: Color) -> Color {
    let is_white_better := WHITE.contrast(paper) >= BLACK.contrast(paper);
    return if is_white_better { WHITE } else { BLACK };
};

const slider_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, slider: *present.SliderDraw) {
    let look := painter.look();
    let style := &look.style;
    let body := painter.body(widget.bounds);
    let color := painter.state_color(&style.text);
    let height := math.round(painter.row_height(widget.role) * 0.2);

    // Where the pointer is read, moved along with the body.
    let mut track := slider.track;
    track.x += body.x - widget.bounds.x;
    track.y = math.round(body.y + (body.height - height) * 0.5);
    track.height = height;
    painter.track(track, height * 0.5, style.track);
    let mut reached := track;
    reached.width = math.round(track.width * math.clamp(slider.share, 0.0 ..= 1.0));
    painter.track(reached, height * 0.5, if widget.state.is_disabled { style.track } else { style.accent });

    painter.knob(.{ reached.far().x, track.y + height * 0.5 }, height, look.outline, color);
    painter.label_line(widget, body, body.x + look.padding, color);
};

const dropdown_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, dropdown: *present.DropdownDraw) {
    let look := painter.look();
    let body := painter.body(widget.bounds);
    let color := painter.state_color(&look.style.text);
    let arrow := math.round(painter.row_height(widget.role) * 0.18);
    painter.label_line(widget, body, body.x + look.padding, color);

    let mut value := body;
    value.width = body.width - look.padding * 2.0 - arrow * 2.0;
    painter.line(widget.role, dropdown.chosen, value, .end, color);

    let x := body.far().x - look.padding - arrow;
    let y := body.y + math.round(body.height * 0.5);
    let tip := (if dropdown.is_open { -arrow } else { arrow }) * 0.5;
    painter.triangle(.{ .{ x - arrow, y - tip }, .{ x + arrow, y - tip }, .{ x, y + tip } }, color);
};

const menu_item_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, item: *present.MenuItemDraw) {
    let look := painter.look();
    let style := &look.style;
    let state := &widget.state;
    let body := widget.bounds;
    let mark := math.round(painter.row_height(widget.role) * MENU_MARK_SHARE);
    let middle := body.y + math.round(body.height * 0.5);
    let right := body.far().x - look.padding;

    // Without paper at rest, as an item of a list is, and lit as long as its submenu shows.
    let mut paper := style.button.focused.mixed(style.button.pressed, state.press);
    paper.alpha *= if item.is_lit { 1.0 } else { math.max(state.focus, state.press) };
    if paper.alpha > 0.0 {
        painter.fill(body, paper, look.radius);
    }
    let edge := present.color_with_alpha(
        style.accent,
        style.accent.alpha * (if item.is_lit { 1.0 } else { state.focus }),
    );
    if edge.alpha > 0.0 {
        let mut bar := body;
        bar.width = look.focus_bar;
        painter.fill(bar, edge);
    }

    let color := painter.state_color(&style.text);
    if item.is_checked {
        let center: f32x2 = .{ body.x + look.padding + mark * 0.5, middle };
        painter.circle(center, math.round(mark * 0.25), color);
    }
    // Every item leaves the check its slot, so the labels of a menu begin in one column.
    let left := body.x + look.padding + mark + look.padding;
    let words: Rect = .{ x = left, y = body.y, width = math.max(right - left, 0.0), height = body.height };
    painter.line(widget.role, widget.label, words, .start, color);
    if item.is_submenu {
        let arrow := math.round(mark * 0.3);
        let tip := right - mark * 0.5 + arrow * 0.5;
        let back := tip - arrow;
        painter.triangle(.{ .{ back, middle - arrow }, .{ back, middle + arrow }, .{ tip, middle } }, color);
    } else {
        painter.line(widget.role, item.hint, words, .end, style.text_dim);
    }
};

/// A line `height` thick under the bytes `range` of a field's text, which begins at `at`.
const field_underline := fn(
    painter: *mut Painter,
    role: ui.TextRole,
    shown: String,
    range: Range(u64),
    at: f32x2,
    height: f32,
    color: Color,
) {
    if range.end <= range.start {
        return;
    }
    let from := advance(painter, role, shown, range.start);
    let to := advance(painter, role, shown, range.end);
    // In text from the right the end lies left of the start.
    let bottom := at.y + painter.look().line_height(role);
    let line: Rect = .{ x = at.x + math.min(from, to), y = bottom - height, width = math.abs(to - from), height };
    painter.fill(line, color);
};

/// `sink` is how far the widget's body moved from where the field was laid out.
const field_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, field: *present.FieldDraw, sink: f32x2) {
    let look := painter.look();
    let style := &look.style;
    let font := painter.font(widget.role);
    let laid := field.bounds.moved(sink);
    let line := look.line_height(widget.role);
    let margin := math.round(look.padding * 0.5);
    let bar := painter.stroke(2.0);
    // The box is the track's in every state. The focused colour is for letters on the accent and would be lost on it.
    let color := if widget.state.is_disabled { style.text.disabled } else { style.text.normal };

    painter.track(laid, look.radius, style.track);
    if let .some(share) := field.fill {
        let mut reached := laid;
        reached.width = math.round(laid.width * math.clamp(share, 0.0 ..= 1.0));
        if reached.width > 0.0 {
            painter.fill(reached, style.selection, look.radius);
        }
    }
    if field.is_editing {
        let under: Rect = .{ x = laid.x, y = laid.far().y - bar, width = laid.width, height = bar };
        painter.fill(under, style.accent);
    }

    // Mirrored, the box is turned round and what is in it only moves with it: text, caret and selection keep their order
    // as the letters of one word do.
    let mirror := painter.mirror;
    let box := painter.mirrored(laid);
    painter.mirror = 0.0;

    // Cut inside the margin, where the layout scrolled the line to, and not half a letter into the border.
    let inner: Rect = .{
        x = box.x + margin,
        y = box.y,
        width = math.max(box.width - margin * 2.0, 0.0),
        height = box.height,
    };
    painter.clip_to(.some(inner));
    let x := inner.x - field.shift;
    let y := math.round(box.y + (box.height - line) * 0.5);

    if field.content.count == 0 and field.composing.count == 0 {
        painter.letters(font, field.placeholder, .{ x, y }, style.text_dim);
    }
    if field.is_editing {
        // Behind the letters, one stretch for each run of one direction.
        for span in field.selection {
            let width := math.max(span.y - span.x, bar);
            painter.fill(.{ x = x + span.x, y, width, height = line }, style.selection);
        }
    }
    let is_composing := field.is_editing and field.composing.count > 0;
    // What is composed stands where it will land, so the letters behind the caret make room for it.
    let shown := if is_composing {
        f"{field.content[..field.caret]}{field.composing}{field.content[field.caret..]}"
    } else {
        field.content
    };
    painter.letters(font, shown, .{ x, y }, color);

    if field.is_editing {
        let mut caret := x + field.caret_x;
        if is_composing {
            let composed := field.caret .. field.caret + field.composing.count;
            field_underline(painter, widget.role, shown, composed, .{ x, y }, painter.stroke(1.0), style.text_dim);
            // What the input method would change next.
            let chosen := field.caret + field.composing_selected.start .. field.caret + field.composing_selected.end;
            field_underline(painter, widget.role, shown, chosen, .{ x, y }, bar, style.accent);
            caret = x + math.round(advance(painter, widget.role, shown, composed.end));
        }
        // At the end of a scrolled line the caret stands on the margin, so the box cuts it and not the margin.
        painter.clip_to(.some(box));
        let turns := context.clock.elapsed().seconds() / (CARET_BLINK * 2.0);
        if turns - math.floor(turns) < 0.5 {
            painter.fill(.{ x = math.round(caret), y, width = bar, height = line }, color);
        }
    }
    painter.clip_to(.none);
    painter.mirror = mirror;
};

const picker_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, picker: *present.PickerDraw) {
    let look := painter.look();
    let style := &look.style;
    let body := painter.body(widget.bounds);
    let sink: f32x2 = .{ body.x - widget.bounds.x, body.y - widget.bounds.y };
    let plane := picker.plane.moved(sink);
    let hue := picker.hue.moved(sink);
    let alpha := picker.alpha.moved(sink);
    let swatch := picker.swatch.moved(sink);
    let hsv := picker.hsv;

    let vivid := hue_color(hsv.hue);
    let clear := TRANSPARENT;
    painter.gradient(plane, .{ WHITE, vivid, vivid, WHITE });
    painter.gradient(plane, .{ clear, clear, BLACK, BLACK });

    // Red at both ends.
    let mut top := hue.y;
    let mut from := hue_color(0.0);
    for band in 1 ..= HUE_BANDS {
        let share := convert.round_nearest(f32, band) / convert.round_nearest(f32, HUE_BANDS);
        let bottom := math.round(hue.y + hue.height * share);
        let to := hue_color(share * HUE_DEGREES);
        painter.gradient(.{ x = hue.x, y = top, width = hue.width, height = bottom - top }, .{ from, from, to, to });
        top = bottom;
        from = to;
    }

    let solid := present.color_with_alpha(picker.value, 1.0);
    let none := present.color_with_alpha(picker.value, 0.0);
    painter.track(alpha, 0.0, style.track);
    painter.gradient(alpha, .{ none, solid, solid, none });
    painter.track(swatch, look.radius, style.track);
    painter.fill(swatch, picker.value);

    // A ring on the plane and a notch across each bar.
    let unit := painter.stroke(2.0);
    let mark := style.text.normal;
    let center: f32x2 = .{
        math.round(plane.x + plane.width * hsv.saturation),
        math.round(plane.y + plane.height * (1.0 - hsv.value)),
    };
    painter.circle(center, unit * 3.0, mark);
    painter.circle(center, unit * 2.0, solid);
    let down := math.round(hue.y + hue.height * hsv.hue / HUE_DEGREES);
    painter.fill(.{ x = hue.x - unit, y = down - unit, width = hue.width + unit * 2.0, height = unit * 2.0 }, mark);
    let across := math.round(alpha.x + alpha.width * hsv.alpha);
    let notch: Rect = .{
        x = across - unit,
        y = alpha.y - unit,
        width = unit * 2.0,
        height = alpha.height + unit * 2.0,
    };
    painter.fill(notch, mark);

    field_draw(painter, widget, &picker.field, sink);
    // In the picker's first row and not in the middle of the whole.
    let mut first := body;
    first.height = painter.row_height(widget.role);
    painter.label_line(widget, first, body.x + look.padding, painter.state_color(&style.text));
};

const hue_color := fn(hue: f32) -> Color {
    let shade: Hsv = .{ hue, saturation = 1.0, value = 1.0 };
    return Color.from_hsv(shade);
};

/// An icon without a picture of its own is cut from the style's sheet, so one sheet holds a program's whole set.
const icon_draw := fn(painter: *mut Painter, icon: *ui.Icon, bounds: Rect, tint: Color) {
    let path := if icon.texture.count > 0 { icon.texture } else { painter.look().style.icon_sheet };
    if path.count == 0 {
        painter.miss(.picture_unnamed);
        return;
    }
    painter.picture_draw(path, icon.source, bounds, icon.tint.or(tint));
};

/// Black on white whatever the theme, since many readers refuse a light code on a dark ground.
const qr_draw := fn(painter: *mut Painter, code: *qr.Code, bounds: Rect) {
    // A code read in a mirror is another one or none, so only its place is turned round.
    let place := painter.mirrored(bounds);
    let mirror := painter.mirror;
    painter.mirror = 0.0;
    painter.fill(place, WHITE);

    // Whole pixels a module and the rest around it, so none is wider than its neighbour and none is blurred.
    let modules := convert.round_nearest(f32, code.size + 2 * qr.QUIET_ZONE);
    let module := math.floor(math.min(place.width, place.height) / modules);
    if module < 1.0 {
        painter.miss(.no_room);
        painter.mirror = mirror;
        return;
    }
    let quiet := module * convert.round_nearest(f32, qr.QUIET_ZONE);
    let left := place.x + math.floor((place.width - module * modules) * 0.5) + quiet;
    let top := place.y + math.floor((place.height - module * modules) * 0.5) + quiet;
    for row in 0 .. code.size {
        // One rectangle for each run of dark modules, about 600 where there are 1000 modules.
        let mut start: u32 = 0;
        for column in 0 ..= code.size {
            if column < code.size and code.is_dark(column, row) {
                continue;
            }
            if column > start {
                let run: Rect = .{
                    x = left + convert.round_nearest(f32, start) * module,
                    y = top + convert.round_nearest(f32, row) * module,
                    width = convert.round_nearest(f32, column - start) * module,
                    height = module,
                };
                painter.fill(run, BLACK);
            }
            start = column + 1;
        }
    }
    painter.mirror = mirror;
};

const radial_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, wheel: *present.RadialDraw) {
    let look := painter.look();
    let style := &look.style;
    let center := widget.bounds.center();
    let height := painter.row_height(widget.role);
    let count := wheel.items.count;

    // One disc under all of it, so the wheel reads as one thing over a busy world.
    painter.circle(center, wheel.radius + height * 0.5 + look.padding, style.panel);
    painter.circle(center, wheel.hole, style.track);
    // Toward the lit item, which is how a stick is held.
    if let .some(lit) := wheel.lit and lit < count {
        let end := radial.spot(center, wheel.radius - height * 0.5, lit, count);
        painter.strokes(.{ center, end }, painter.stroke(3.0), style.accent);
    }

    let font := painter.font(widget.role);
    for index in 0 .. count {
        let words := wheel.items[index];
        let is_lit := wheel.lit.or(count) == index;
        let spot := radial.spot(center, wheel.radius, index, count);
        let width := math.ceil(math.max(font.width(words), height));
        let chip: Rect = .{
            x = spot.x - math.round(width * 0.5 + look.padding),
            y = spot.y - math.round(height * 0.5),
            width = width + look.padding * 2.0,
            height,
        };
        painter.fill(chip, if is_lit { style.accent } else { style.button.normal }, look.radius);
        painter.line(widget.role, words, chip, .center, if is_lit { style.text.focused } else { style.text.normal });
    }
};

// Readouts.

/// `> LABEL`, the mark of a section.
const chevron_line := fn(painter: *mut Painter, widget: *present.WidgetDraw, at: f32x2, chevron: Color, words: Color) {
    let width := painter.tracked(widget.role, ">", at, chevron) + painter.look().tracking;
    painter.tracked(widget.role, widget.label, .{ at.x + width, at.y }, words);
};

/// One thin bar filled to the exact share, its last pixels lighter, where the reading stands. The cells are for the
/// presenters that have such.
const meter_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, meter: *present.MeterDraw) {
    let look := painter.look();
    let style := &look.style;
    let bounds := widget.bounds;
    painter.tracked(widget.role, widget.label, .{ bounds.x, bounds.y }, widget.color);
    let mut caption := bounds;
    caption.height = look.line_height(widget.role);
    painter.line(widget.role, meter.value, caption, .end, style.text_dim);
    if meter.cells == 0 or meter.bar.width <= 0.0 {
        return;
    }

    let height := math.max(math.round(meter.bar.height * 0.5), 2.0);
    let y := math.round(meter.bar.y + (meter.bar.height - height) * 0.5);
    let radius := height * 0.5;
    let mut bar: Rect = .{ x = meter.bar.x, y, width = meter.bar.width, height };
    painter.fill(bar, style.line, radius);
    let filled := math.round(meter.bar.width * math.clamp(meter.share, 0.0 ..= 1.0));
    if filled < 1.0 {
        return;
    }
    // A bar shorter than it is high would have no round ends.
    bar.width = math.max(filled, height);
    painter.fill(bar, widget.color, radius);
    let head := math.min(height, filled);
    bar.x = bar.far().x - head;
    bar.width = head;
    painter.fill(bar, widget.color.mixed(WHITE, readout.METER_HEAD_SHARE), radius);
};

const heat_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, heat: *present.HeatDraw) {
    let style := &painter.look().style;
    let bounds := widget.bounds;
    let y := math.round(bounds.y + (bounds.height - painter.look().line_height(widget.role)) * 0.5);
    chevron_line(painter, widget, .{ bounds.x, y }, widget.color, widget.color);
    let strip := heat.strip;
    if strip.width < 1.0 {
        painter.miss(.no_room);
        return;
    }
    if heat.samples.count == 0 {
        painter.fill(strip, style.track);
        return;
    }
    // A column for each sample while they fit, else one a pixel with the hottest of its samples. Columns of one colour
    // are one rectangle, which covers what they would have.
    let columns := math.min(heat.samples.count, convert.saturate(u64, math.floor(strip.width)));
    let mut run_start := math.round(strip.x);
    let mut left := run_start;
    let mut run_color: Color = TRANSPARENT;
    for column in 0 .. columns {
        let share := convert.round_nearest(f32, column + 1) / convert.round_nearest(f32, columns);
        let color := readout.heat_color(style, heat.tone, readout.heat_share(heat, column, columns));
        if column > 0 and color != run_color {
            painter.fill(.{ x = run_start, y = strip.y, width = left - run_start, height = strip.height }, run_color);
            run_start = left;
        }
        run_color = color;
        left = math.round(strip.x + strip.width * share);
    }
    painter.fill(
        .{ x = run_start, y = strip.y, width = math.max(left - run_start, 1.0), height = strip.height },
        run_color,
    );
};

const pair_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, pair: *present.PairDraw) {
    let look := painter.look();
    let bounds := widget.bounds;
    let small: ui.TextRole = if widget.role == .title { .body } else { .small };
    let font := painter.font(widget.role);
    let y := bounds.y + look.line_height(small);
    painter.tracked(small, widget.label, .{ bounds.x, bounds.y }, widget.color);
    painter.letters(font, pair.value, .{ bounds.x, y }, look.style.text.normal);

    // Near the value's baseline, so a small unit reads as part of the number.
    let below := (look.line_height(widget.role) - look.line_height(small)) * 0.8;
    let after := math.round(bounds.x + font.width(pair.value) + look.padding * 0.5);
    painter.letters(painter.font(small), pair.unit, .{ after, math.round(y + below) }, look.style.text_dim);
};

const segment_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, segment: *present.ChoiceDraw) {
    let look := painter.look();
    let style := &look.style;
    let bounds := widget.bounds;
    let is_chosen := segment.is_on and not widget.state.is_disabled;
    let edge := painter.stroke(1.0);
    let mut paper := painter.state_color(&style.button);
    if is_chosen {
        paper = paper.mixed(style.accent, ui.CHOSEN_SHARE * 0.5);
    }
    painter.fill(bounds, paper, look.radius);

    if is_chosen {
        let ring := present.color_with_alpha(style.accent, style.accent.alpha * RING_ALPHA);
        painter.outline(bounds, ring, look.radius, edge);
        let mut bar := bounds;
        bar.width = look.focus_bar;
        painter.fill(bar, style.accent);
    } else if widget.state.focus > 0.0 {
        let ring := present.color_with_alpha(style.text_dim, style.text_dim.alpha * widget.state.focus);
        painter.outline(bounds, ring, look.radius, edge);
    }
    let color := if is_chosen { style.text.focused } else { painter.state_color(&style.text) };
    painter.line(widget.role, widget.label, present.inset(bounds, look.padding), .center, color);
};

const tag_draw := fn(painter: *mut Painter, widget: *present.WidgetDraw, marker: *present.TagDraw) {
    let look := painter.look();
    let bounds := widget.bounds;
    let mut x := bounds.x;
    switch marker.shape {
        case .chip: {
            let paper := look.style.button.normal.mixed(marker.tone, readout.TAG_WASH);
            painter.fill(bounds, present.color_with_alpha(paper, 1.0), look.radius);
            x += math.round(look.padding * 0.75);
        };
        case .pill: {
            let radius := math.round(bounds.height * 0.5);
            painter.fill(
                bounds,
                present.color_with_alpha(marker.tone, marker.tone.alpha * readout.TAG_WASH * 0.5),
                radius,
            );
            painter.outline(bounds, marker.tone, radius, painter.stroke(1.0));
            x += math.round(look.padding * 0.75);
        };
        case .dot: {
        };
    }
    if marker.has_dot {
        let dot := math.round(look.line_height(widget.role) * 0.4);
        painter.circle(.{ x + dot * 0.5, bounds.y + bounds.height * 0.5 }, dot * 0.5, marker.tone);
        x += dot + math.round(look.padding * 0.5);
    }
    painter.label_line(widget, bounds, x, widget.color);
};

// Charts.

const chart_draw := fn(painter: *mut Painter, drawn: *present.ChartDraw, bounds: Rect) {
    let look := painter.look();
    let style := &look.style;
    let frame := drawn.frame;
    painter.track(bounds, look.radius, style.track);
    let plot := present.inset(bounds, painter.pixels(2.0));
    if plot.width <= 0.0 or plot.height <= 0.0 {
        painter.miss(.no_room);
        return;
    }

    // The grid is in the colour of rules, so it reads as paper and not as data.
    let hairline := painter.stroke(1.0);
    for tick in frame.y_ticks.view() {
        let y := math.round(frame.y_at(plot, convert.saturate(f32, *tick)));
        painter.fill(.{ x = plot.x, y, width = plot.width, height = hairline }, style.line);
    }
    for tick in frame.x_ticks.view() {
        let x := math.round(frame.x_at(plot, *tick));
        painter.fill(.{ x, y = plot.y, width = hairline, height = plot.height }, style.line);
    }

    for index in 0 .. drawn.chart.series.count {
        let series := &drawn.chart.series[index];
        if series.kind == .bar {
            chart_bars(painter, frame, index, series.recent(), plot);
        } else {
            chart_points(painter, frame, series, plot, frame.colors[index]);
        }
    }

    // A line at the pointer, and a ring at the point of each series whose value is read out.
    let .some(hover) := frame.hover else {
        return;
    };
    let guide := math.round(frame.x_at(plot, hover.x));
    painter.fill(.{ x = guide, y = plot.y, width = hairline, height = plot.height }, style.text_dim);
    let dot := painter.stroke(chart.DOT);
    for index in 0 .. drawn.chart.series.count {
        let points := drawn.chart.series[index].recent();
        if let .some(nearest) := points.nearest(hover.x) and frame.holds(points.x(nearest)) {
            let at := point_at(frame, plot, points, nearest);
            painter.circle(at, dot * 2.0, style.text.normal);
            painter.circle(at, dot * 1.25, frame.colors[index]);
        }
    }
};

const point_at := fn(frame: *chart.Frame, plot: Rect, points: chart.Points, index: u64) -> f32x2 {
    return .{ frame.x_at(plot, points.x(index)), frame.y_at(plot, points.values[index]) };
};

const chart_bars := fn(painter: *mut Painter, frame: *chart.Frame, index: u64, points: chart.Points, plot: Rect) {
    let width := math.max(math.round(frame.bar_width(plot)), 1.0);
    let offset := frame.bar_offset(plot, index);
    let floor := math.round(frame.y_at(plot, frame.bar_floor));
    for point in 0 .. points.values.count {
        if not math.is_finite(points.values[point]) or not frame.holds(points.x(point)) {
            continue;
        }
        let at := point_at(frame, plot, points, point);
        let end := math.round(at.y);
        let bar: Rect = .{
            x = math.round(at.x + offset),
            y = math.min(end, floor),
            width,
            height = math.abs(floor - end),
        };
        painter.fill(bar, frame.colors[index]);
    }
};

/// A line through the points in their order, or a dot at each: for a scatter, and for a line that has only one.
const chart_points := fn(painter: *mut Painter, frame: *chart.Frame, series: *chart.Series, plot: Rect, color: Color) {
    let points := series.recent();
    let mut places: f32x2[chart.POINTS_MAX] = .{};
    let mut count: u64 = 0;
    for index in 0 .. points.values.count {
        if not math.is_finite(points.x(index)) {
            continue;
        }
        if not math.is_finite(points.values[index]) {
            chart_run(painter, series, places[..count], plot, color);
            count = 0;
        } else if frame.holds(points.x(index)) {
            let at := point_at(frame, plot, points, index);
            places[count] = .{ at.x, math.round(at.y) };
            count += 1;
        }
    }
    chart_run(painter, series, places[..count], plot, color);
};

/// The points between two gaps.
const chart_run := fn(
    painter: *mut Painter,
    series: *chart.Series,
    places: Slice(*mut f32x2),
    plot: Rect,
    color: Color,
) {
    if series.kind != .line or places.count < 2 {
        let radius := painter.stroke(chart.DOT);
        for place in places {
            painter.circle(*place, radius, color);
        }
        return;
    }
    if series.is_filled {
        // Before the line, which then lies on its edge.
        let wash := present.color_with_alpha(color, color.alpha * chart.FILL_SHARE);
        let floor := plot.far().y;
        for index in 1 .. places.count {
            let from := places[index - 1];
            let to := places[index];
            painter.triangle(.{ from, to, .{ to.x, floor } }, wash);
            painter.triangle(.{ from, .{ to.x, floor }, .{ from.x, floor } }, wash);
        }
    }
    painter.polyline(places, painter.stroke(chart.LINE_WIDTH), color);
};
