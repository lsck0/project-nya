//! The presenter that writes an interface as a web page with every widget where the layout has it: the picture of the
//! window, in the browser's letters. A click lands on what a click in the window lands on. `engine/ui/document` is the
//! other one, whose controls the browser lays out.
//!
//! Without a script the page is one form, as a document is: a button posts it, and the strips beside a scrollbar's thumb
//! are buttons that page the list. With `is_live` one script sends the pointer, the wheel, a finger's drag and the keys
//! to `document.EVENT_PATH`, and puts the changed elements of the answer into the page.
//!
//! ```nya
//! #http.Route.{ method = .get, path = "/" }
//! const map_get := fn(exchange: *mut http.Exchange) -> Result(http.Status, error.Error) {
//!     let mut visit := clients.open(exchange)!;
//!     interface.session_restore(&visit.browser.interface);
//!     shown.reset(&visit.browser);
//!     draw_pass(&mut application);
//!     visit.browser.interface = interface.session();
//!     clients.close(exchange, &visit)!;
//!     return shown.send(exchange, .{ title = "Map", is_live = true });
//! }
//!
//! #http.Route.{ method = .post, path = document.EVENT_PATH }
//! const map_event := fn(exchange: *mut http.Exchange) -> Result(http.Status, error.Error) {
//!     let mut visit := clients.open(exchange)!;
//!     let posted := exchange.body(document.Event)!;
//!     // First the page as this visitor has it. Until then the form is the last visitor's.
//!     interface.session_restore(&visit.browser.interface);
//!     shown.reset(&visit.browser);
//!     draw_pass(&mut application);
//!     _ = clients.checked(exchange, shown.event(PASSES, &mut application, &mut visit.browser, &posted))!;
//!     input_pass(&mut application);
//!     shown.reset(&visit.browser);
//!     draw_pass(&mut application);
//!     visit.browser.interface = interface.session();
//!     clients.close(exchange, &visit)!;
//!     return shown.fragment_send(exchange);
//! }
//! ```
//!
//! What a page cannot show is the paper of the ground, a picture of an icon, two sizes of letters, mirroring, and what
//! moves between two frames: growth on focus, the bounce of a press, a shaking word. A colour picker stands as its label.
//! For a picker and for words a browser may lay out itself, take a document.
scope page;

const arena := scope "std/arena";
const chart := scope "engine/ui/desktop/chart";
const convert := scope "std/convert";
const document := scope "engine/ui/document";
const error := scope "std/error";
const html := scope "std/html";
const http := scope "std/http";
const input := scope "engine/input";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const readout := scope "engine/ui/game/readout";
const storage := scope "std/memory";
const style_sheet := scope "engine/ui/style_sheet";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ Color } := scope "std/color";
const .{ Rect } := scope "std/rect";
const .{ attributes, css, script } := html;
const .{ Clipboard } := scope "engine/ui/core";

/// How wide a letter is beside its size. Every usual font of equal letters is at or below 0.602, so a size of a cell's
/// width over this never outgrows the cell.
const LETTER_WIDTH: f32 = 0.61;

/// A heat strip is an element a column, so a long history is put into at most this many.
const HEAT_COLUMNS_MAX: u64 = 96;

/// The most one event may turn the wheel, in pixels.
const WHEEL_PIXELS_MAX: f32 = 2000.0;


pub const Page := struct {
    options: document.Options;
    form: document.Form;
    board: document.Board;
    markup: style_sheet.Markup;
    looks: Slice(*mut present.Look);
    /// The colours of the style at depth 0 as the page names them, built once with that look and read by every rule.
    /// Unwritten until `has_look`.
    palette: Slice(*mut style_sheet.Token);
    scales: f32[present.LOOKS_MAX] = .{};
    depth: u64 = 0;
    has_look: b8 = false;
    /// The program chose no colours, so the page names them and the browser may take the light ones.
    follows_scheme: b8 = false;
    /// Of the browser this pass is for.
    surface: f32x2 = document.VIEWPORT_DEFAULT;
    /// Where the button drawn last is pressed.
    pressable: Rect = .{};
    object: live.Object;
};

pub const PRESENTER: present.Presenter(Page) = .{ name = "page", look_build, look_use, measure, advance, fit, draw };

pub const Page.create := fn(
    options: document.Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Page, arena.OutOfMemory)
requires options.cell.x > 0.0 and options.cell.y > 0.0
{
    let form := document.Form.create(options.memory, site)!;
    let looks := options.memory.push_uninitialized(present.Look, present.LOOKS_MAX, site)!;
    let palette := options.memory.push_uninitialized(style_sheet.Token, style_sheet.TOKENS, site)!;
    let board := document.Board.create(options.memory);
    // Last of the calls that can fail, since it holds an arena of its own that a failure after it would leave.
    let markup := style_sheet.Markup.create(options.memory, document.WIDGETS_MAX * 4, document.BODY_BYTES_MAX, site)!;
    return .value(
        .{
            options,
            form,
            board,
            markup,
            looks,
            palette,
            object = context.live.open(&document.PRESENTED, "page", site),
        },
    );
};

#resource.Release
pub const Page.destroy := fn(page: *mut Page) {
    page.markup.destroy();
    context.live.close(page.object);
};

/// Forgets the last pass and takes the browser the next one is for. Call it before each draw pass, and never between a
/// post and its replay.
pub const Page.reset := fn(page: *mut Page, browser: *document.Browser) {
    page.form.reset();
    page.markup.reset();
    page.board.pasted = "";
    page.pressable = .{};
    page.surface = browser.viewport();
};

pub const Page.statistics := fn(page: *Page) -> document.Statistics {
    return document.statistics_of(&page.form, &page.markup);
};

/// The elements of the last pass.
pub const Page.body := fn(page: *mut Page) -> html.Safe {
    return page.markup.body_closed(page.form.row_rest());
};

/// For the `Input` of the program's passes.
pub const Page.clipboard := fn(page: *mut Page) -> Clipboard {
    return page.board.clipboard();
};

const Page.tokens := fn(page: *Page) -> html.Css {
    if page.has_look {
        return style_sheet.tokens_with(&page.looks[0], page.palette, page.follows_scheme);
    }
    let plain: ui.Style = .{};
    let look := present.look_scale(&plain, 1.0);
    return style_sheet.tokens(&look);
};

/// The page's rules: the tokens of its look, the faces, the size of the surface, and one rule for every kind of widget.
pub const Page.style := fn(page: *Page, fonts: Slice(*style_sheet.Font) = .{}) -> html.Css {
    let width := style_sheet.pixels(page.surface.x);
    let height := style_sheet.pixels(page.surface.y);
    let least := style_sheet.pixels(document.VIEWPORT_MIN);
    let letter := page.options.cell.x / LETTER_WIDTH;
    let size := style_sheet.css_text(f"{letter:.2}");
    let line := style_sheet.pixels(page.options.cell.y);
    return css"{page.tokens()}{style_sheet.font_faces(fonts)}#nya-surface{{width:{width}px;height:{height}px;min-width:{least}px;min-height:{least}px;font-size:{size}px;line-height:{line}px}
{STYLE}";
};

/// Answers with the whole page.
@trace("ui.page.send")
pub const Page.send := fn(
    page: *mut Page,
    exchange: *mut http.Exchange,
    head: document.Head,
) -> Result(http.Status, error.Error) {
    document.presented_note(page.object, &page.form, &page.markup);
    // Asked on every page, so a browser that can tells its size with the first request, and is not laid out twice.
    exchange.response.header_set("Accept-CH", document.CLIENT_HINTS)!;
    exchange.response.header_set("Critical-CH", document.CLIENT_HINTS)!;
    return document.page_send(
        exchange,
        &page.form,
        &head,
        &document.Frame.{
            style = page.style(head.fonts),
            form_open = html"<form id=\"nya-surface\" method=\"post\">
",
            body = page.body(),
            form_close = html"</form>
",
            script = SCRIPT,
        },
    );
};

/// Answers a live event with the elements alone, which the script puts into the page. `is_once` is the page's, for the
/// forms of its uploads come new with every answer.
@trace("ui.page.fragment")
pub const Page.fragment_send := fn(
    page: *mut Page,
    exchange: *mut http.Exchange,
    is_once: b8 = false,
) -> Result(http.Status, error.Error) {
    document.presented_note(page.object, &page.form, &page.markup);
    exchange.response.header_set("Cache-Control", "no-store")!;
    let uploads := page.form.upload_forms(exchange.memory, is_once)!;
    let closing := html"{page.form.row_rest()}{uploads}{page.board.copied_take()}";
    exchange.response.html(page.markup.body_closed(closing))!;
    return .value(.ok);
};

// Events.

/// The browser's names of the keys an interface moves by. The script sends no other.
const key_read := fn(name: String) -> ?input.Key {
    return switch name {
        case "ArrowUp": { .some(.up) };
        case "ArrowDown": { .some(.down) };
        case "ArrowLeft": { .some(.left) };
        case "ArrowRight": { .some(.right) };
        case "PageUp": { .some(.page_up) };
        case "PageDown": { .some(.page_down) };
        case "Home": { .some(.home) };
        case "End": { .some(.end) };
        case "Enter": { .some(.enter) };
        case "Escape": { .some(.escape) };
        case " ": { .some(.space) };
        case _: { .none };
    };
};

/// The two keys that write the clipboard. A paste comes with its text and not as a key.
const copy_key_read := fn(name: String) -> ?input.Key {
    return switch name {
        case "c": { .some(.c) };
        case "x": { .some(.x) };
        case _: { .none };
    };
};

/// A point on the surface, and the pixels a wheel turned there.
const Page.point_read := fn(page: *Page, value: String) -> ?f32x3 {
    let numbers := document.numbers_read(value)?;
    let is_inside := numbers.x >= 0.0 and numbers.y >= 0.0 and numbers.x <= page.surface.x
        and numbers.y <= page.surface.y;
    return if is_inside { .some(numbers) } else { .none };
};

/// Replays one event of the live script with the pointer and the keys. A `resize` changes `browser` and nothing else.
/// The caller then runs its passes and answers with `fragment_send`.
@trace("ui.page.event")
pub const Page.event := fn(
    page: *mut Page,
    $passes: document.Passes($Program),
    application: *mut Program,
    browser: *mut document.Browser,
    posted: *document.Event,
) -> Result(document.Outcome, document.Refused) {
    page.board.begin(if posted.event == .paste { posted.value } else { "" });
    switch posted.event {
        case .click, .input, .text, .submit, .left: {
            return page.form.event(passes, application, posted);
        };
        case .wheel: {
            let .some(turned) := page.point_read(posted.value) else {
                return .error(.refused(.event_malformed));
            };
            // The page sends pixels, and a notch scrolls a step, so a pixel of a finger stays a pixel of the list.
            let pixels := math.clamp(turned.z, -WHEEL_PIXELS_MAX ..= WHEEL_PIXELS_MAX);
            document.wheel(turned.xy, -pixels / page.scroll_step());
        };
        case .key: {
            let held := text.strip_prefix(posted.value, "Control+");
            let bare := text.strip_prefix(posted.value, "Shift+");
            let named := if let .some(letter) := held { copy_key_read(letter) } else { key_read(
                bare.or(posted.value),
            ) };
            let .some(key) := named else {
                return .error(.refused(.event_malformed));
            };
            page.focus_take(passes, application, posted)!;
            let modifiers: input.Modifiers = if held is .some(_) {
                .{ .left_control }
            } else if bare is .some(_) {
                .{ .left_shift }
            } else {
                .{}
            };
            document.key_tap(key, modifiers);
        };
        case .paste: {
            page.focus_take(passes, application, posted)!;
            document.key_tap(.v, .{ .left_control });
        };
        case .resize: {
            let .some(size) := document.numbers_read(posted.value) else {
                return .error(.refused(.event_malformed));
            };
            if size.x <= 0.0 or size.y <= 0.0 {
                return .error(.refused(.event_malformed));
            }
            browser.resize(size.xy, size.z == 1.0);
        };
        case .change, .color: {
            return .error(.refused(.event_malformed));
        };
    }
    return .value(.replayed);
};

/// The browser's focus is the person's. The interface may have another from before they moved on with tab.
const Page.focus_take := fn(
    page: *Page,
    $passes: document.Passes($Program),
    application: *mut Program,
    posted: *document.Event,
) -> Result(void, document.Refused) {
    if posted.id.count > 0 and let .some(widget) := page.form.widget_of(posted.key()!) {
        passes.focus(application, widget);
    }
};

const Page.scroll_step := fn(page: *Page) -> f32 {
    let step := if page.has_look { page.looks[0].scroll_step } else { 0.0 };
    return math.max(step, 1.0);
};

// The seam.

const look_build := fn(page: *mut Page, depth: u64, style: *ui.Style, scale: f32) -> present.Look {
    assert depth < page.looks.count;
    let mut look := present.look_scale(style, scale);
    for role in 0 .. look.line_heights.count {
        look.line_heights[role] = page.options.cell.y;
    }
    look.title_bar = math.round(page.options.cell.y + look.padding * 0.5);
    look.title_inset = math.round(look.padding * 0.25);
    look.title_gap = look.padding;
    page.looks[depth] = look;
    page.scales[depth] = scale;
    if depth == 0 {
        let entries := style_sheet.palette(style);
        storage.copy(page.palette, entries[..]);
        page.has_look = true;
        page.follows_scheme = style_sheet.tokens_are_default(entries[..]);
    }
    return look;
};

const look_use := fn(page: *mut Page, depth: u64) {
    assert depth < page.looks.count;
    page.depth = depth;
};

const measure := fn(page: *mut Page, _: ui.TextRole, content: String, room: f32, overflow: ui.Overflow) -> f32x2 {
    return document.cells_measure(page.options.cell, content, room, overflow);
};

const advance := fn(page: *mut Page, _: ui.TextRole, content: String, bytes: u64) -> f32 {
    return document.cells_width(page.options.cell, text.truncate(content, bytes));
};

const fit := fn(page: *mut Page, _: ui.TextRole, content: String, room: f32) -> u64 {
    return document.cells_fit(page.options.cell, content, room);
};

const is_pressable := fn(kind: present.Kind) -> b8 {
    return switch kind {
        case .button, .selectable, .radio, .toggle, .dropdown, .section, .row, .menu_item, .segment, .chrome: { true };
        case .scrim, .page, .panel, .label, .slider, .field, .color_picker, .chart, .icon, .qr, .grip, .scrollbar,
            .rule, .stripe, .underline, .upload, .radial, .header, .meter, .heat, .pair, .tag: { false };
    };
};

const control_of := fn(widget: *present.WidgetDraw) -> document.Control {
    if widget.state.is_disabled {
        return .none;
    }
    if is_pressable(widget.kind()) {
        return .submit;
    }
    return if widget.content is .field(_) {
        .text
    } else if widget.content is .slider(_) {
        .range
    } else if widget.content is .scrollbar(_) {
        .scroll
    } else {
        .none
    };
};

const draw := fn(page: *mut Page, widget: *present.WidgetDraw) {
    // A browser has no address for the paper's texture, so the page's own ground stands.
    if widget.content is .page {
        return;
    }
    let control := control_of(widget);
    let reach := if widget.is_unclipped { widget.bounds } else { widget.bounds.intersection(widget.clip) };
    page.markup.write_some(page.form.row_words(widget));
    let is_first := page.form.drawn == 0;
    let name := page.form.add(widget, control, reach);

    // A label over the button it names lets a press through, since without a script only the button posts.
    let is_inert := widget.content is .label(_) and covers(page.pressable, widget.bounds);
    if control == .submit {
        page.pressable = reach;
    }

    let row := page.form.row_begin(&name, widget);
    // Everything from here is built in pieces that are garbage once the element is written, so they go back with it.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let element := switch page.element(&name, widget, control, is_inert, row) {
        case .value(made): { made };
        case .error(.out_of_memory): {
            page.markup.drop();
            return;
        };
    };
    // The look goes with every body and not with the first page alone, so a style changed by an event arrives with it.
    if is_first {
        _ = page.markup.write(
            html"<style id=\"nya-theme\">{page.tokens()}</style>
",
        );
    }
    _ = page.markup.write(element);
};

const covers := fn(outer: Rect, inner: Rect) -> b8 {
    return outer.width > 0.0 and outer.height > 0.0 and inner.x >= outer.x and inner.y >= outer.y
        and inner.far().x <= outer.far().x and inner.far().y <= outer.far().y;
};

/// One widget: its place and its look as inline rules, its state as attributes the sheet reads, and what it shows.
const Page.element := fn(
    page: *Page,
    name: *document.Name,
    widget: *present.WidgetDraw,
    control: document.Control,
    is_inert: b8,
    row: html.Attributes,
) -> Result(html.Safe, arena.OutOfMemory) {
    let kind := style_sheet.kind_name(widget.kind());
    let press := if control == .submit { name.press_attributes() } else { attributes"" };
    let seen := if control == .text { attributes" data-seen=\"{name.seen}\"" } else { attributes"" };
    let state := widget_attributes(widget, is_inert);
    let role := role_attributes(widget, name);
    let content := page.content(name, widget)!;
    let own := attributes" id=\"{name.id}\" class=\"nya-{kind}\" style=\"{frame_rules(widget)}{page.color_rules(widget)}{page.look_rules(widget)}\"{press}{seen}{state}{role}{row}";
    if control == .submit {
        return .value(
            html"<button{own}>{content}</button>
",
        );
    }
    if let .scrollbar(scrollbar) := &widget.content and control == .scroll {
        let pages := page_buttons(name, widget, scrollbar);
        return .value(
            html"<div{own}>{content}</div>
{pages}",
        );
    }
    return .value(
        html"<div{own}>{content}</div>
",
    );
};

const place_rules := fn(bounds: Rect, layer: s32) -> html.Css {
    let left := style_sheet.pixels(bounds.x);
    let top := style_sheet.pixels(bounds.y);
    let width := style_sheet.pixels(bounds.width);
    let height := style_sheet.pixels(bounds.height);
    return css"left:{left}px;top:{top}px;width:{width}px;height:{height}px;z-index:{layer}";
};

/// Where the widget is, how far it has faded in, and what of it the clip leaves: a row scrolled half under a header
/// shows half.
const frame_rules := fn(widget: *present.WidgetDraw) -> html.Css {
    let place := place_rules(widget.bounds, widget.layer);
    let share := style_sheet.css_text(f"{widget.opacity:.3}");
    let opacity := if widget.opacity < 1.0 { css";opacity:{share}" } else { css"" };
    if widget.is_unclipped {
        return css"{place}{opacity}";
    }
    let bounds := widget.bounds;
    let clip := widget.clip;
    let top := style_sheet.pixels(math.max(clip.y - bounds.y, 0.0));
    let right := style_sheet.pixels(math.max(bounds.far().x - clip.far().x, 0.0));
    let bottom := style_sheet.pixels(math.max(bounds.far().y - clip.far().y, 0.0));
    let left := style_sheet.pixels(math.max(clip.x - bounds.x, 0.0));
    if top == 0 and right == 0 and bottom == 0 and left == 0 {
        return css"{place}{opacity}";
    }
    return css"{place}{opacity};clip-path:inset({top}px {right}px {bottom}px {left}px)";
};

/// A rule that sets `property` to a colour. A colour of the style is named, so it follows the light or dark the browser
/// picked, and one that cannot be seen writes nothing and leaves the sheet's.
const Page.color_rule := fn(page: *Page, property: html.Css, color: Color) -> html.Css {
    if not (color.alpha > 0.0) {
        return css"";
    }
    if page.follows_scheme {
        if let .some(token) := style_sheet.token_find(page.palette, color) {
            let name := style_sheet.css_text(token);
            return css";{property}:var(--nya-{name})";
        }
    }
    return css";{property}:{style_sheet.color_css(color)}";
};

/// The colour the program gave this widget, over the style's. A label in the colour of the text inherits it, which is
/// most of what a table is made of.
const Page.color_rules := fn(page: *Page, widget: *present.WidgetDraw) -> html.Css {
    let kind := widget.kind();
    if kind == .rule or kind == .stripe or kind == .underline {
        return css"";
    }
    if kind == .label and page.follows_scheme {
        let token := style_sheet.token_find(page.palette, widget.color);
        if token.or("") == "text" {
            return css"";
        }
    }
    return page.color_rule(css"color", widget.color);
};

const Page.outline_rules := fn(page: *Page, look: *present.Look) -> html.Css {
    if look.outline <= 0.0 {
        return css"";
    }
    let ink := page.color_rule(css"border-color", look.style.ink);
    return css";border:{style_sheet.pixels(look.outline)}px solid{ink}";
};

const radius_rule := fn(look: *present.Look) -> html.Css {
    return if look.radius > 0.0 { css";border-radius:{style_sheet.pixels(look.radius)}px" } else { css"" };
};

const shadow_rule := fn(look: *present.Look) -> html.Css {
    if look.shadow_blur <= 0.0 {
        return css"";
    }
    let drop := style_sheet.pixels(look.shadow_drop);
    let blur := style_sheet.pixels(look.shadow_blur);
    return css";box-shadow:0 {drop}px {blur}px {style_sheet.color_css(look.style.shadow)}";
};

/// The state's fill as a property the sheet reads and not as a fill, which would cover its hover and its chosen wash.
/// Focus is the sheet's too: it shows only while the keys move it, or a click's would stay lit.
const Page.button_rules := fn(page: *Page, look: *present.Look, state: *present.WidgetState) -> html.Css {
    let colors := &look.style.button;
    let fill := if state.is_disabled {
        colors.disabled
    } else if state.is_held {
        colors.pressed
    } else {
        colors.normal
    };
    return page.color_rule(css"--nya-btn", fill);
};

/// The program's style at this depth over the fixed sheet, from the same look a window draws with.
const Page.look_rules := fn(page: *Page, widget: *present.WidgetDraw) -> html.Css {
    let look := &page.looks[page.depth];
    let style := &look.style;
    return switch &widget.content {
        case .panel(panel): {
            if panel.options.is_frameless {
                css""
            } else {
                let fill := page.color_rule(css"background", panel.options.fill.or(style.panel));
                css"{fill}{page.outline_rules(look)}{radius_rule(look)}{shadow_rule(look)}"
            }
        };
        case .scrim: {
            let fill := page.color_rule(css"background", style.scrim);
            let blur := if look.blur > 0.0 {
                css";backdrop-filter:blur({style_sheet.pixels(look.blur)}px)"
            } else {
                css""
            };
            css"{fill}{blur}"
        };
        // Their inputs paint themselves, so the look reaches them as properties they inherit.
        case .field(_): {
            let track := page.color_rule(css"--nya-track", style.track);
            let pad := if look.padding > 0.0 {
                css";--nya-pad:{style_sheet.pixels(math.round(look.padding * 0.5))}px"
            } else {
                css""
            };
            let radius := if look.radius > 0.0 { css";--nya-radius:{style_sheet.pixels(look.radius)}px" } else { css"" };
            css"{track}{radius}{pad}"
        };
        case .slider(_): {
            let accent := page.color_rule(css"--nya-accent", style.accent);
            let track := page.color_rule(css"--nya-track", style.track);
            css"{accent}{track}"
        };
        case .button, .selectable(_), .radio(_), .menu_item(_), .dropdown(_), .upload(_): {
            page.body_rules(look, &widget.state)
        };
        case .toggle(_): {
            let accent := page.color_rule(css"--nya-accent", style.accent);
            let track := page.color_rule(css"--nya-track", style.track);
            css"{accent}{track}{page.body_rules(look, &widget.state)}"
        };
        case .segment(_): { css"{page.button_rules(look, &widget.state)}{radius_rule(look)}" };
        case .meter(_), .heat(_): { page.color_rule(css"--tone", widget.color) };
        case .tag(marker): { page.color_rule(css"--tone", marker.tone) };
        case .underline, .rule, .stripe: { page.color_rule(css"background", widget.color) };
        case .label(label): {
            let lines := if label.overflow == .wrap {
                css";white-space:normal;overflow-wrap:anywhere;align-items:flex-start"
            } else {
                css""
            };
            let align := switch label.align {
                case .start: { css"" };
                case .center: { css";justify-content:center" };
                case .end: { css";justify-content:flex-end" };
            };
            css"{lines}{align}{text_shadow_rule(style, page.scales[page.depth])}"
        };
        case .page, .color_picker(_), .chart(_), .icon(_), .qr(_), .section(_), .chrome(_), .grip(_), .scrollbar(_),
            .radial(_), .header(_), .pair(_), .row(_): { css"" };
    };
};

const Page.body_rules := fn(page: *Page, look: *present.Look, state: *present.WidgetState) -> html.Css {
    let fill := page.button_rules(look, state);
    let hover := page.color_rule(css"--nya-btn-hover", look.style.button.focused);
    let press := page.color_rule(css"--nya-btn-press", look.style.button.pressed);
    return css"{fill}{hover}{press}{page.outline_rules(look)}{radius_rule(look)}{shadow_rule(look)}";
};

/// CSS has no line around letters that lies under them, so an outline is eight copies behind the word, and a shadow one
/// more. A look keeps both without the scale.
const text_shadow_rule := fn(style: *ui.Style, scale: f32) -> html.Css {
    let around := style_sheet.pixels(math.round(style.text_outline * scale));
    let has_outline := style.text_outline_color.alpha > 0.0 and around > 0;
    let has_shadow := style.text_shadow.alpha > 0.0;
    if not has_outline and not has_shadow {
        return css"";
    }
    let outline := if has_outline {
        let color := style_sheet.color_css(style.text_outline_color);
        let slant := style_sheet.pixels(math.round(style.text_outline * scale * math.sqrt(0.5)));
        let straight := css"{around}px 0px 0 {color},-{around}px 0px 0 {color},0px {around}px 0 {color},0px -{around}px 0 {color}";
        css"{straight},{slant}px {slant}px 0 {color},-{slant}px {slant}px 0 {color},{slant}px -{slant}px 0 {color},-{slant}px -{slant}px 0 {color}"
    } else {
        css""
    };
    let between := if has_outline and has_shadow { css"," } else { css"" };
    let shadow := if has_shadow {
        let across := style_sheet.pixels(math.round(style.text_shadow_offset.x * scale));
        let down := style_sheet.pixels(math.round(style.text_shadow_offset.y * scale));
        css"{across}px {down}px 0 {style_sheet.color_css(style.text_shadow)}"
    } else {
        css""
    };
    return css";text-shadow:{outline}{between}{shadow}";
};

/// The state for the sheet, and what a press means for the script.
const widget_attributes := fn(widget: *present.WidgetDraw, is_inert: b8) -> html.Attributes {
    let inert := if is_inert { attributes" data-inert=\"1\"" } else { attributes"" };
    let disabled := if widget.state.is_disabled { attributes" data-disabled=\"1\" aria-disabled=\"true\"" } else { attributes"" };
    let focused := if widget.state.is_focused { attributes" data-focused=\"1\"" } else { attributes"" };
    let held := if widget.state.is_held { attributes" data-held=\"1\"" } else { attributes"" };
    let is_frameless := if let .panel(panel) := &widget.content { panel.options.is_frameless } else { false };
    let frameless := if is_frameless { attributes" data-frameless=\"1\"" } else { attributes"" };
    let press := if is_pressable(widget.kind()) { attributes" data-nya=\"click\"" } else { attributes"" };
    return attributes"{inert}{disabled}{focused}{held}{frameless}{press}";
};

const on_attribute := fn(is_on: b8) -> html.Attributes {
    return if is_on { attributes" data-on=\"1\"" } else { attributes" data-on=\"0\"" };
};

/// What a screen reader says of an element that is only a box to the browser.
const role_attributes := fn(widget: *present.WidgetDraw, name: *document.Name) -> html.Attributes {
    return switch &widget.content {
        case .button, .chrome(_): { attributes" role=\"button\"" };
        case .section(mark): { attributes" role=\"button\" aria-expanded=\"{mark.mark == .expanded}\"" };
        case .dropdown(dropdown): {
            attributes" role=\"button\" aria-haspopup=\"listbox\" aria-expanded=\"{dropdown.is_open}\" aria-label=\"{widget.label}: {dropdown.chosen}\""
        };
        // Each stands alone on the page, and an option outside of a list box is read as nothing.
        case .selectable(choice), .row(choice): {
            attributes" role=\"button\" aria-pressed=\"{choice.is_on}\"{on_attribute(choice.is_on)}"
        };
        case .menu_item(item): {
            attributes"{document.menu_role(item)}{on_attribute(item.is_lit)}"
        };
        case .toggle(choice): {
            let role := if choice.is_box { "checkbox" } else { "switch" };
            let shape := if choice.is_box { attributes" data-box=\"1\"" } else { attributes"" };
            attributes" role=\"{role}\" aria-checked=\"{choice.is_on}\"{shape}{on_attribute(choice.is_on)}"
        };
        case .radio(choice), .segment(choice): {
            attributes" role=\"radio\" aria-checked=\"{choice.is_on}\"{on_attribute(choice.is_on)}"
        };
        case .meter(meter): {
            let reached := style_sheet.pixels(math.round(meter.share * 100.0));
            attributes" role=\"meter\" aria-valuemin=\"0\" aria-valuemax=\"100\" aria-valuenow=\"{reached}\" aria-label=\"{widget.label}\""
        };
        case .header(header): {
            let bare := if header.is_bare { attributes" data-bare" } else { attributes"" };
            attributes" role=\"heading\" aria-level=\"3\"{bare}"
        };
        case .tag(marker): {
            let shape := switch marker.shape {
                case .chip: { "chip" };
                case .pill: { "pill" };
                case .dot: { "dot" };
            };
            attributes" data-shape=\"{shape}\""
        };
        case .qr(_): { attributes" role=\"img\" aria-label=\"{widget.label}\"" };
        case .heat(_): { attributes" role=\"img\" aria-label=\"{widget.label}\"" };
        case .label(_): { name.said_attribute() };
        case .scrim, .grip(_), .scrollbar(_), .rule, .stripe, .underline(_): { attributes" aria-hidden=\"true\"" };
        case .page, .panel(_), .slider(_), .field(_), .color_picker(_), .chart(_), .icon(_), .upload(_), .radial(
            _,
        ), .pair(_): { attributes"" };
    };
};

/// What stands in the element.
const Page.content := fn(
    page: *Page,
    name: *document.Name,
    widget: *present.WidgetDraw,
) -> Result(html.Safe, arena.OutOfMemory) {
    let label := widget.label;
    let bounds := widget.bounds;
    let disabled := if widget.state.is_disabled { attributes" disabled" } else { attributes"" };
    return .value(
        switch &widget.content {
            case .label(_), .button, .selectable(_), .radio(_), .section(_), .segment(_), .chrome(_), .scrim, .page,
                .color_picker(_), .icon(_), .grip(_), .scrollbar(_), .rule, .stripe, .underline: { html"{label}" };
            case .row(_): { html"" };
            case .header(header): {
                let chevron := if header.is_bare { html"" } else { html"<b>&gt;</b>" };
                html"{chevron}{label}"
            };
            case .meter(meter): { meter_content(label, bounds, meter)! };
            case .heat(heat): { page.heat_content(label, bounds, heat)! };
            case .pair(pair): {
                let unit := if pair.unit.count > 0 { html"<small>{pair.unit}</small>" } else { html"" };
                html"<span>{label}</span><div><b>{pair.value}</b>{unit}</div>"
            };
            case .tag(marker): {
                // A reader skips the dot, which only says the tone again.
                let dot := if marker.has_dot { html"<b aria-hidden=\"true\">&#9679;</b>" } else { html"" };
                html"{dot}{label}"
            };
            case .toggle(_): { html"{label}<i></i>" };
            case .menu_item(item): {
                let check := if item.is_checked { "\u{2713} " } else { "" };
                let end := if item.is_submenu { "\u{25B8}" } else { item.hint };
                html"<span>{check}{label}</span><small>{end}</small>"
            };
            case .dropdown(dropdown): { html"{dropdown.chosen} ▾" };
            case .slider(slider): {
                let place := document.range_place(slider.share);
                let left := style_sheet.pixels(slider.track.x - bounds.x);
                let width := style_sheet.pixels(slider.track.width);
                html"{label}{name.drawn_field()}<input type=\"range\" name=\"{name.id}\" min=\"0\" max=\"{document.RANGE_MAX}\" value=\"{place}\" aria-label=\"{label}\" data-nya=\"input\" style=\"left:{left}px;top:0;width:{width}px;height:100%\"{disabled}>"
            };
            case .field(field): {
                let kind := if field.is_masked { "password" } else { "text" };
                let place := inner_place(field.bounds, bounds);
                html"{label}{name.drawn_field()}<input type=\"{kind}\" name=\"{name.id}\" maxlength=\"{field.bytes_max}\" value=\"{document.field_text(field)}\" placeholder=\"{field.placeholder}\"{document.filled_attribute(field)} aria-label=\"{document.field_name(label, field)}\" data-nya=\"text\" style=\"{place}\"{disabled}>"
            };
            case .panel(panel): { title(label, panel) };
            case .qr(code): {
                let words := html"{label}";
                style_sheet.qr_image(code, "100%", "100%")!.or(words)
            };
            case .upload(upload): { page.form.upload_controls(name, widget, upload, false) };
            case .chart(plot): { page.chart_content(label, bounds, plot)! };
            case .radial(radial): {
                let items := document.radial_items(radial, on_attribute(true));
                html"<ol role=\"listbox\">{items}</ol>"
            };
        },
    );
};

/// A part of a widget, from the widget's own corner.
const inner_place := fn(part: Rect, bounds: Rect) -> html.Css {
    let left := style_sheet.pixels(part.x - bounds.x);
    let top := style_sheet.pixels(part.y - bounds.y);
    let width := style_sheet.pixels(part.width);
    let height := style_sheet.pixels(part.height);
    return css"left:{left}px;top:{top}px;width:{width}px;height:{height}px";
};

/// The words in the bar the layout kept for them, between the buttons at its two ends.
const title := fn(label: String, panel: *present.PanelDraw) -> html.Safe {
    if label.count == 0 {
        return html"";
    }
    let left := style_sheet.pixels(panel.inset.x + panel.title_room.x);
    let right := style_sheet.pixels(panel.inset.x + panel.title_room.y);
    let top := style_sheet.pixels(panel.inset.y);
    let height := style_sheet.pixels(panel.bar);
    return html"<span class=\"nya-title\" style=\"left:{left}px;right:{right}px;top:{top}px;height:{height}px\">{label}</span>";
};

const MeterCell := enum u8 {
    off;
    on;
    head;
};

const meter_cell_html := fn(cell: *MeterCell) -> html.Safe {
    return switch *cell {
        case .head: { html"<i data-on data-head></i>" };
        case .on: { html"<i data-on></i>" };
        case .off: { html"<i></i>" };
    };
};

const meter_content := fn(
    label: String,
    bounds: Rect,
    meter: *present.MeterDraw,
) -> Result(html.Safe, arena.OutOfMemory) {
    let cells := context.temporary.push_uninitialized(MeterCell, meter.cells)!;
    for index in 0 .. meter.cells {
        cells[index] = if index + 1 == meter.filled {
            .head
        } else if index < meter.filled {
            .on
        } else {
            .off
        };
    }
    let place := inner_place(meter.bar, bounds);
    return .value(
        html"<span style=\"color:var(--tone)\">{label}<small>{meter.value}</small></span><p style=\"{place}\">{html.each(cells, meter_cell_html)}</p>",
    );
};

const Page.heat_content := fn(
    page: *Page,
    label: String,
    bounds: Rect,
    heat: *present.HeatDraw,
) -> Result(html.Safe, arena.OutOfMemory) {
    let style := &page.looks[page.depth].style;
    let room := convert.saturate(u64, math.floor(math.max(heat.strip.width, 0.0)));
    let columns := math.min(math.min(heat.samples.count, HEAT_COLUMNS_MAX), room);
    let colors := context.temporary.push_uninitialized(Color, columns)!;
    for column in 0 .. columns {
        colors[column] = readout.heat_color(style, heat.tone, readout.heat_share(heat, column, columns));
    }
    let place := inner_place(heat.strip, bounds);
    return .value(
        html"<span style=\"color:var(--tone)\">&gt; {label}</span><p style=\"{place}\" aria-hidden=\"true\">{html.each(colors, heat_cell_html)}</p>",
    );
};

const heat_cell_html := fn(color: *Color) -> html.Safe {
    let paint := style_sheet.css_text(f"#{color.to_u32() >> 8:0>6x}");
    return html"<i style=\"background:{paint}\"></i>";
};

/// The strip on either side of the thumb. At the end of its way there is no strip, and nothing to page to.
const page_buttons := fn(
    name: *document.Name,
    widget: *present.WidgetDraw,
    scrollbar: *present.ScrollbarDraw,
) -> html.Safe {
    let strip := scrollbar.strip;
    let thumb := widget.bounds;
    let is_down := scrollbar.axis == .down;
    let back: Rect = if is_down {
        .{ x = strip.x, y = strip.y, width = strip.width, height = thumb.y - strip.y }
    } else {
        .{ x = strip.x, y = strip.y, width = thumb.x - strip.x, height = strip.height }
    };
    let forward: Rect = if is_down {
        .{ x = strip.x, y = thumb.far().y, width = strip.width, height = strip.far().y - thumb.far().y }
    } else {
        .{ x = thumb.far().x, y = strip.y, width = strip.far().x - thumb.far().x, height = strip.height }
    };
    let back_button := if back.width < 1.0 or back.height < 1.0 {
        html""
    } else {
        let label := if is_down { "page up" } else { "page left" };
        document.page_button(name, true, label, place_rules(back, widget.layer))
    };
    let forward_button := if forward.width < 1.0 or forward.height < 1.0 {
        html""
    } else {
        let label := if is_down { "page down" } else { "page right" };
        document.page_button(name, false, label, place_rules(forward, widget.layer))
    };
    return html"{back_button}{forward_button}";
};

// Charts, as an SVG of one element a series and not one a point.

const Page.chart_content := fn(
    page: *Page,
    label: String,
    bounds: Rect,
    plot: *present.ChartDraw,
) -> Result(html.Safe, arena.OutOfMemory) {
    let style := &page.looks[page.depth].style;
    let width := style_sheet.pixels(bounds.width);
    let height := style_sheet.pixels(bounds.height);
    let ground: Rect = .{ width = math.truncate(bounds.width), height = math.truncate(bounds.height) };
    let frame := plot.frame;

    let mut lines := text.Buffer.create(context.temporary);
    for place in frame.y_ticks.view() {
        lines.write(f"M0 {frame.y_at(ground, convert.round_nearest(f32, *place)):.1}H{width}")!;
    }
    for place in frame.x_ticks.view() {
        lines.write(f"M{frame.x_at(ground, *place):.1} 0V{height}")!;
    }
    let ticks := if lines.view().count > 0 {
        html"<path fill=\"none\" stroke-width=\"1\" stroke=\"{style_sheet.color_text(style.line)}\" d=\"{lines.view()}\"/>"
    } else {
        html""
    };

    let drawn := context.temporary.push_uninitialized(html.Safe, plot.chart.series.count)!;
    for index in 0 .. plot.chart.series.count {
        drawn[index] = series_content(plot, index, ground)!;
    }
    let series := html.each(drawn, fn(part) *part);

    let guide := if let .some(hover) := frame.hover {
        let path := f"M{frame.x_at(ground, hover.x):.1} 0V{height}";
        html"<path stroke-width=\"1\" d=\"{path}\" stroke=\"{style_sheet.color_text(style.text_dim)}\"/>"
    } else {
        html""
    };
    return .value(
        html"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} {height}\" width=\"100%\" height=\"100%\" role=\"img\" aria-label=\"{label}\">{ticks}{series}{guide}</svg>",
    );
};

const series_content := fn(plot: *present.ChartDraw, index: u64, ground: Rect) -> Result(html.Safe, arena.OutOfMemory) {
    let frame := plot.frame;
    let series := &plot.chart.series[index];
    let points := series.recent();
    if points.values.count == 0 {
        return .value(html"");
    }
    let color := frame.colors[index];
    let paint := style_sheet.color_text(color);
    let bar := if series.kind == .bar { math.max(frame.bar_width(ground), 1.0) } else { 0.0 };
    let offset := if series.kind == .bar { frame.bar_offset(ground, index) } else { 0.0 };
    let floor := frame.y_at(ground, frame.bar_floor);

    let mut shape := text.Buffer.create(context.temporary);
    let mut wash := text.Buffer.create(context.temporary);
    let places := context.temporary.push_uninitialized(
        f32x2,
        if series.kind == .scatter { points.values.count } else { 0 },
    )!;
    let mut dot_count: u64 = 0;
    // The stretch of a line that is being drawn: where it began and how far it has come.
    let mut stretch: ?f32x2 = .none;
    let bottom := style_sheet.pixels(ground.height);
    for point in 0 .. points.values.count {
        let place := points.x(point);
        if not frame.holds(place) {
            continue;
        }
        if not math.is_finite(points.values[point]) {
            if let .some(done) := stretch {
                wash.write(f"L{done.y:.1} {bottom}L{done.x:.1} {bottom}z")!;
            }
            stretch = .none;
            continue;
        }
        let x := frame.x_at(ground, place);
        let y := frame.y_at(ground, points.values[point]);
        switch series.kind {
            case .line: {
                // A stretch of one point is a dot, by the round ends of the line.
                let step := if stretch is .some(_) { f"L{x:.1} {y:.1}" } else { f"M{x:.1} {y:.1}h0" };
                shape.write(step)!;
                wash.write(step)!;
                stretch = .some(.{ if let .some(begun) := stretch { begun.x } else { x }, x });
            };
            case .bar: {
                let top := math.min(y, floor);
                let bottom := math.max(y, floor);
                shape.write(f"M{x + offset:.1} {top:.1}h{bar:.1}V{bottom:.1}h-{bar:.1}z")!;
            };
            case .scatter: {
                places[dot_count] = .{ x, y };
                dot_count += 1;
            };
        }
    }

    // The browser shows it beside the pointer, which is the readout a page without a script still has.
    let name := if series.label.count > 0 { html"<title>{series.label}</title>" } else { html"" };
    let outline := shape.view();
    return .value(
        switch series.kind {
            case .line: {
                let thickness := f"{chart.LINE_WIDTH:.1}";
                let line := html"<path fill=\"none\" stroke-linecap=\"round\" stroke-width=\"{thickness}\" stroke=\"{paint}\" d=\"{outline}\">{name}</path>";
                if series.is_filled and outline.count > 0 {
                    // Each stretch closed along the bottom of the plot.
                    if let .some(done) := stretch {
                        wash.write(f"L{done.y:.1} {bottom}L{done.x:.1} {bottom}z")!;
                    }
                    let tint := style_sheet.color_text(present.color_with_alpha(color, color.alpha * chart.FILL_SHARE));
                    html"<path stroke=\"none\" fill=\"{tint}\" d=\"{wash.view()}\"/>{line}"
                } else {
                    line
                }
            };
            case .bar: { html"<path fill=\"{paint}\" d=\"{outline}\">{name}</path>" };
            case .scatter: { html"<g fill=\"{paint}\">{html.each(places[..dot_count], dot_html)}{name}</g>" };
        },
    );
};

const dot_html := fn(place: *f32x2) -> html.Safe {
    let across := f"{place.x:.1}";
    let down := f"{place.y:.1}";
    let radius := f"{chart.DOT:.1}";
    return html"<circle cx=\"{across}\" cy=\"{down}\" r=\"{radius}\"/>";
};

const STYLE: html.Css = css"html,body{{margin:0;min-height:100%;color:var(--nya-text);background:var(--nya-bg)}
html{{height:100%}body{{height:100%;display:flex;align-items:safe center;justify-content:safe center;font-family:'IBM Plex Mono',ui-monospace,'SF Mono','JetBrains Mono','DejaVu Sans Mono',Menlo,Consolas,'Liberation Mono',monospace}
#nya-surface{{position:relative;flex:none;overflow:hidden;touch-action:pinch-zoom}
#nya-surface>*{{position:absolute;box-sizing:border-box;white-space:nowrap;display:flex;align-items:center;transition:background .08s,color .08s,opacity .12s}
:where(#nya-surface>button){{font:inherit;color:inherit;background:none;border:0;margin:0;padding:0;text-align:inherit}
#nya-surface>input[type=hidden],#nya-surface>style{{display:none}
#nya-surface>[hidden]{{display:none}
#nya-surface>.nya-enter{{left:-10000px;top:0;width:1px;height:1px;overflow:hidden;opacity:0}
[data-inert]{{pointer-events:none}
#nya-surface[data-point]{{cursor:pointer}
.nya-panel{{background:var(--nya-panel);border-radius:var(--nya-radius)}
.nya-panel[data-frameless]{{background:none;border:0;box-shadow:none}
.nya-title{{position:absolute;display:flex;align-items:center;justify-content:center;font-weight:600;color:var(--nya-text-strong);overflow:hidden}
.nya-button,.nya-selectable,.nya-dropdown,.nya-toggle,.nya-radio,.nya-section{{background:var(--nya-btn);border-radius:var(--nya-radius);cursor:pointer;justify-content:center;overflow:hidden}
.nya-button:hover,.nya-selectable:hover,.nya-dropdown:hover,.nya-toggle:hover,.nya-radio:hover,.nya-section:hover{{background:var(--nya-btn-hover)}
.nya-button:active,.nya-selectable:active{{background:var(--nya-btn-press)}
.nya-button,.nya-dropdown,.nya-section{{box-shadow:inset 0 0 0 1px var(--nya-line)}
.nya-section{{justify-content:flex-start;padding:0 var(--nya-inset)}
.nya-selectable{{background:transparent}.nya-selectable[data-focused=\"1\"]{{background:var(--nya-btn-hover)}
.nya-selectable[data-on=\"1\"]{{background:color-mix(in srgb,var(--nya-accent) var(--nya-chosen),var(--nya-btn));color:var(--nya-text-strong)}
.nya-row{{cursor:pointer}.nya-row:hover,.nya-row[data-hover]{{background:color-mix(in srgb,var(--nya-text) var(--nya-row-hover),transparent)}
.nya-row[data-on=\"1\"]{{background:color-mix(in srgb,var(--nya-accent) var(--nya-chosen),transparent)}
.nya-menu_item{{cursor:pointer;justify-content:space-between;gap:var(--nya-inset);padding:0 var(--nya-inset);border-radius:var(--nya-radius)}
.nya-menu_item:hover,.nya-menu_item[data-focused=\"1\"],.nya-menu_item[data-on=\"1\"]{{background:var(--nya-btn-hover)}
.nya-menu_item[data-disabled]{{opacity:.5;cursor:default}.nya-menu_item small{{color:var(--nya-dim);font-size:inherit}
.nya-toggle,.nya-slider,.nya-field{{justify-content:space-between;padding:0 var(--nya-inset)}
.nya-toggle i{{width:28px;height:16px;border-radius:8px;background:var(--nya-track);position:relative}
.nya-toggle i::after{{content:'';position:absolute;top:2px;left:2px;width:12px;height:12px;border-radius:50%;background:var(--nya-text);transition:left .12s}
.nya-toggle[data-on=\"1\"] i{{background:var(--nya-accent)}
.nya-toggle[data-on=\"1\"] i::after{{left:14px}
.nya-toggle[data-box]{{flex-direction:row-reverse;justify-content:flex-end;gap:var(--nya-inset)}
.nya-toggle[data-box] i{{width:16px;height:16px;border-radius:4px}
.nya-toggle[data-box] i::after{{display:none}
.nya-toggle[data-box][data-on=\"1\"] i::after{{display:block;left:5px;top:2px;width:4px;height:8px;border-radius:0;background:none;border:solid var(--nya-text-strong);border-width:0 2px 2px 0;transform:rotate(45deg)}
.nya-radio{{justify-content:flex-start;padding:0 var(--nya-inset)}
.nya-field input,.nya-slider input{{position:absolute;margin:0;box-sizing:border-box}
.nya-field input{{background:var(--nya-track);color:var(--nya-text);border:0;border-radius:var(--nya-radius);font:inherit;padding:0 var(--nya-pad);box-shadow:inset 0 0 0 1px var(--nya-line)}
.nya-field input::placeholder{{color:var(--nya-dim)}
.nya-field input:focus{{outline:none;box-shadow:inset 0 0 0 1px var(--nya-accent),0 0 0 3px color-mix(in srgb,var(--nya-accent) 30%,transparent)}
.nya-slider input{{accent-color:var(--nya-accent)}
.nya-upload{{gap:var(--nya-inset);padding:0 0 0 var(--nya-inset);background:var(--nya-track);overflow:hidden}
.nya-upload input{{flex:1;min-width:0;font:inherit;color:inherit}
.nya-upload button{{align-self:stretch;font:inherit;color:inherit;background:var(--nya-btn);border:0;border-radius:inherit;padding:0 var(--nya-inset);cursor:pointer}
.nya-upload button:hover{{background:var(--nya-btn-hover)}.nya-upload button:active{{background:var(--nya-btn-press)}
.nya-scrim{{background:var(--nya-scrim)}
.nya-rule{{background:var(--nya-line)}
.nya-chart{{background:var(--nya-track);border-radius:var(--nya-radius)}.nya-chart svg{{display:block;overflow:visible}
.nya-underline{{background:var(--nya-accent)}
.nya-scrollbar{{background:var(--nya-dim);opacity:.55;border-radius:99px}
.nya-scrollbar[data-held=\"1\"]{{background:var(--nya-text);opacity:1}
.nya-scroll-page{{cursor:pointer;border-radius:99px}.nya-scroll-page:hover{{background:color-mix(in srgb,var(--nya-text) 12%,transparent)}
.nya-header,.nya-meter,.nya-heat,.nya-pair{{letter-spacing:var(--nya-tracking)}
.nya-header{{align-items:flex-start;border-bottom:var(--nya-rule) solid var(--nya-line);gap:var(--nya-tracking)}.nya-header b{{font-weight:400;color:var(--nya-dim)}.nya-header[data-bare]{{border-bottom:0}
.nya-tag{{align-items:center;gap:.5ch;padding:0 .6ch}.nya-tag[data-shape=chip]{{background:color-mix(in srgb,var(--tone) 16%,var(--nya-btn))}.nya-tag[data-shape=pill]{{border:1px solid var(--tone);border-radius:999px;background:color-mix(in srgb,var(--tone) 8%,transparent)}.nya-tag[data-shape=dot]{{padding:0}.nya-tag b{{color:var(--tone);font-weight:400}
.nya-meter,.nya-pair{{flex-direction:column;align-items:stretch;justify-content:flex-start}
.nya-meter>span{{display:flex;justify-content:space-between;font-size:.86em}.nya-meter small{{letter-spacing:0;color:var(--nya-dim);font-size:inherit}
.nya-meter>p,.nya-heat>p{{position:absolute;display:flex;margin:0;gap:var(--nya-meter-gap)}.nya-meter i{{flex:1;background:var(--nya-line)}.nya-heat i{{flex:1;background:var(--nya-track)}
.nya-meter i[data-on]{{background:var(--tone)}.nya-meter i[data-head]{{background:color-mix(in srgb,var(--tone),#fff 40%)}
.nya-heat{{font-size:.86em}.nya-heat>p{{gap:0}
.nya-pair>span{{font-size:.86em;color:var(--nya-dim)}.nya-pair b{{font-weight:400;letter-spacing:0;color:var(--nya-text)}.nya-pair small{{letter-spacing:0;color:var(--nya-dim);margin-left:.5ch}
.nya-segment{{background:var(--nya-btn);border-radius:var(--nya-radius);justify-content:center;cursor:pointer;overflow:hidden}.nya-segment:hover{{background:var(--nya-btn-hover)}
.nya-segment[data-on=\"1\"]{{background:color-mix(in srgb,var(--nya-accent) 15%,var(--nya-btn));color:var(--nya-text-strong);box-shadow:inset var(--nya-focus) 0 0 var(--nya-accent),inset 0 0 0 1px var(--nya-accent)}
[data-disabled=\"1\"]{{opacity:.45;pointer-events:none}
#nya-surface>button:focus-visible{{outline:2px solid var(--nya-accent);outline-offset:-2px}
#nya-notice{{position:fixed;left:0;right:0;bottom:0;margin:0;padding:var(--nya-inset);text-align:center;z-index:2147483647;background:var(--nya-panel);color:var(--nya-text-strong);box-shadow:0 0 0 1px var(--nya-line)}#nya-notice:empty{{display:none}
#nya-said{{position:fixed;width:1px;height:1px;margin:0;overflow:hidden;clip-path:inset(50%);white-space:nowrap}
";

// The answer is compared with the page element by element, so one that did not change is left alone, and the one with the
// focus or a finger on it keeps its node and takes the new words: the server keeps no copy of what it sent. An element is
// found by its widget's id and put where the answer has it, so a line above a field moves nothing into it. One request
// is on its way at a time and the rest wait in order, a value or a turned wheel queued twice as one. A press goes to the
// widget that was under the pointer as it went down, whatever has moved there since. A password on the page is never
// written over, only emptied once the program holds none.
//
// Tab is the browser's, so it reaches what surrounds the page, and a key that moves the focus of the interface moves the
// browser's with it, which is what a screen reader follows. What a dialog covers is inert. The forms of the uploads stand
// beside the surface and are put there anew, and the keys on an upload's button are the browser's.
const SCRIPT: html.Script = script"(function(){{
  var surface=document.getElementById('nya-surface'),notice=document.getElementById('nya-notice');
  var mine=null,held=null,composing=false,queue=[],busy=false,coder=new TextEncoder();
  var merged={{text:1,input:1,wheel:1,resize:1};
  function tell(why){{var words=why?notice.dataset[why]:'';if(notice.textContent!==words)notice.textContent=words;}
  var region=document.getElementById('nya-said'),told=said();
  function said(){{return Array.from(surface.querySelectorAll('[data-said]'),function(t){{return t.textContent;});}
  function say(){{var now=said(),fresh=now.filter(function(words){{return told.indexOf(words)<0;});told=now;if(fresh.length)region.textContent=fresh.join('. ');}
  function keep(words){{
    function byHand(){{var a=document.activeElement,t=document.createElement('textarea');t.value=words;document.body.appendChild(t);t.select();
      var isKept=document.execCommand('copy');t.remove();if(a)a.focus();if(!isKept)tell('uncopied');}
    if(navigator.clipboard)navigator.clipboard.writeText(words).catch(byHand);else byHand();}
  function isTyped(t){{return t.tagName==='INPUT'&&(t.type==='text'||t.type==='password');}
  function fit(t){{var room=Math.min(t.maxLength<0?4096:t.maxLength,4096),kept='';
    for(var letter of t.value){{room-=coder.encode(letter).length;if(room<0)break;kept+=letter;}
    if(kept!==t.value)t.value=kept;return kept;}
  function part(t){{while(t&&t.parentElement!==surface)t=t.parentElement;return t;}
  function aim(t){{return t.value||t.id+(t.dataset.seen?'.'+t.dataset.seen:'');}

  function write(t,n,own){{if(t.type==='file')return;if(t.type==='hidden'){{t.value=n.value;return;}
    var id=part(t).id;
    if(t===mine||own===id||composing&&t===document.activeElement||queue.some(function(m){{return m.id.split('.')[0]===id&&(m.event==='text'||m.event==='input'||m.event==='left');}))return;
    if(t.type==='password'){{if(!n.hasAttribute('data-filled'))t.value='';return;}
    if(t.value!==n.value)t.value=n.value;}
  function sync(old,n,own){{
    for(var i=old.attributes.length-1;i>=0;i--){{var a=old.attributes[i].name;if(!n.hasAttribute(a))old.removeAttribute(a);}
    for(var j=0;j<n.attributes.length;j++){{var b=n.attributes[j];if(old.getAttribute(b.name)!==b.value)old.setAttribute(b.name,b.value);}
    if(old.tagName==='INPUT'){{write(old,n,own);return;}
    var o=Array.from(old.childNodes),m=Array.from(n.childNodes),same=o.length===m.length;
    for(var k=0;same&&k<o.length;k++)same=o[k].nodeName===m[k].nodeName;
    if(!same){{old.replaceChildren.apply(old,m);return;}
    o.forEach(function(c,at){{if(c.nodeType===1)sync(c,m[at],own);else if(c.data!==m[at].data)c.data=m[at].data;});}
  function follow(isKeyed){{var f=surface.querySelector('[data-focused=\"1\"]');if(f&&f.tagName!=='BUTTON')f=f.querySelector('input,button');
    if(f&&document.activeElement!==f&&(isKeyed||!isTyped(f)))f.focus({{preventScroll:true});}
  function cover(){{var scrims=surface.querySelectorAll('.nya-scrim'),scrim=scrims[scrims.length-1],isBefore=true;
    for(var c=surface.firstElementChild;c;c=c.nextElementSibling)if(c.id&&c.tagName!=='STYLE'){{
      var isUnder=!!scrim&&c!==scrim&&(+c.style.zIndex<+scrim.style.zIndex||isBefore&&+c.style.zIndex===+scrim.style.zIndex);if(c===scrim)isBefore=false;if(c.inert!==isUnder)c.inert=isUnder;}}
  function morph(html,m){{
    var own=m.event==='text'||m.event==='input'?m.id:'';
    var next=document.createElement('div');next.innerHTML=html;
    var forms=document.getElementById('nya-uploads');if(forms)forms.remove();forms=next.querySelector('#nya-uploads');if(forms)surface.after(forms);
    var active=document.activeElement,had=active!==surface&&surface.contains(active),pinned=had?part(active):null;
    var copied=next.querySelector('#nya-copied');if(copied){{copied.remove();keep(copied.textContent);}
    var have={{},seen={{},at=null;
    for(var c=surface.firstElementChild;c;c=c.nextElementSibling)if(c.id){{have[c.id]=c;at=at||c;if(c.inert&&c!==pinned)c.inert=false;}
    Array.from(next.children).forEach(function(n){{seen[n.id]=1;var old=have[n.id];
      if(!old){{surface.insertBefore(n,at);return;}
      if((old===pinned||old===held)&&old.tagName===n.tagName)sync(old,n,own);
      else if(old.outerHTML!==n.outerHTML){{if(at===old)at=n;if(old===pinned)pinned=null;old.replaceWith(n);old=n;}
      if(old===pinned)while(at&&at!==old){{var later=at;at=at.nextElementSibling;surface.appendChild(later);}
      if(old===at)at=at.nextElementSibling;else surface.insertBefore(old,at);});
    for(var id in have)if(!seen[id]){{if(have[id]===held){{held.removeAttribute('id');held.style.display='none';}else have[id].remove();}
    cover();
    var now=document.activeElement,isLost=had&&(!surface.contains(now)||now!==surface&&part(now).inert);
    if(isLost||(m.event==='key'||m.event==='paste')&&document.activeElement===m.on)follow(m.event==='key'||m.event==='click'&&!m.value);
    say();
  }
  function pump(){{if(busy||!queue.length)return;busy=true;var m=queue.shift();var v=m.event==='wheel'?m.value+','+Math.round(m.turn):m.value;
    function end(html){{busy=false;
      if(html&&m.event==='resize'){{var s=m.value.split(',');surface.style.width=s[0]+'px';surface.style.height=s[1]+'px';}
      if(html)morph(html,m);pump();}
    fetch('/event',{{method:'POST',headers:{{'content-type':'application/json'},body:JSON.stringify({{id:m.id,event:m.event,value:v,path:location.pathname})})
      .then(function(r){{tell(r.ok?'':'refused');return r.ok?r.text():'';}).then(end,function(){{tell('unreachable');end('');});}
  function send(id,event,value,turn){{var last=queue[queue.length-1];
    if(last&&merged[event]&&last.id===id&&last.event===event){{last.value=value;last.turn+=turn||0;}
    else queue.push({{id:id,event:event,value:value,turn:turn||0,on:document.activeElement});pump();}

  function at(p,box){{var r=box.getBoundingClientRect();return Math.round(p.clientX-r.left)+','+Math.round(p.clientY-r.top);}
  function hit(e){{var t=e.target.closest&&e.target.closest('[data-nya]');if(t&&surface.contains(t))return t;
    if(!e.target.closest||e.target.closest('input,button'))return null;
    return document.elementsFromPoint(e.clientX,e.clientY).find(function(x){{return x.dataset&&x.dataset.nya==='click'&&surface.contains(x);})||null;}
  var down=null;
  surface.addEventListener('submit',function(e){{e.preventDefault();});
  document.addEventListener('pointerdown',function(e){{var t=surface.contains(e.target)?hit(e):null;
    down=t&&t.dataset.nya==='click'?{{aim:aim(t),place:at(e,t),x:e.clientX,y:e.clientY}:null;},true);
  surface.addEventListener('click',function(e){{
    if(!e.detail){{var t=e.target.closest('[data-nya=\"click\"]');if(t)send(aim(t),'click','');return;}
    var pressed=down;down=null;if(!pressed)return;
    var now=hit(e),isHere=now&&aim(now)===pressed.aim,isStill=Math.abs(e.clientX-pressed.x)<8&&Math.abs(e.clientY-pressed.y)<8;
    if(isHere||isStill)send(pressed.aim,'click',pressed.place);});
  var hovered=null,moved=null,isFrameAsked=false;
  function point(){{isFrameAsked=false;var e=moved;moved=null;if(!e)return;var t=hit(e);t=t&&t.dataset.nya==='click'?t:null;if(t===hovered)return;
    if(hovered)hovered.removeAttribute('data-hover');hovered=t;if(t)t.setAttribute('data-hover','1');if(t)surface.setAttribute('data-point','1');else surface.removeAttribute('data-point');}
  surface.addEventListener('mousemove',function(e){{moved=e;if(!isFrameAsked){{isFrameAsked=true;requestAnimationFrame(point);}});
  var keys={{ArrowUp:1,ArrowDown:1,ArrowLeft:1,ArrowRight:1,PageUp:1,PageDown:1,Home:1,End:1,Enter:1,Escape:1,' ':1};
  function focused(){{var a=document.activeElement;return a!==surface&&surface.contains(a)?part(a).id:'';}
  document.addEventListener('keydown',function(e){{var letter=e.key.toLowerCase();if(!(e.ctrlKey||e.metaKey)||e.altKey||e.shiftKey||letter!=='c'&&letter!=='x')return;
    if(document.activeElement.tagName==='INPUT'||String(getSelection()))return;e.preventDefault();send(focused(),'key','Control+'+letter);});
  document.addEventListener('paste',function(e){{if(document.activeElement.tagName==='INPUT')return;var words=e.clipboardData.getData('text/plain');
    if(words){{e.preventDefault();send(focused(),'paste',words);}});
  document.addEventListener('keydown',function(e){{if(!keys[e.key]||e.isComposing||e.ctrlKey||e.altKey||e.metaKey)return;
    var a=document.activeElement,isInside=surface.contains(a);if(a!==document.body&&!isInside)return;
    if(isInside&&isTyped(a)){{
      if(e.key==='Enter'){{e.preventDefault();mine=null;send(aim(part(a)),'submit',fit(a));}
      else if(e.key==='Escape'){{e.preventDefault();a.blur();}
      return;}
    if(isInside&&(a.tagName==='INPUT'&&e.key!=='Escape'||a.form&&a.form!==surface||a.tagName==='BUTTON'&&(e.key==='Enter'||e.key===' ')))return;
    e.preventDefault();
    send(focused(),'key',(e.shiftKey?'Shift+':'')+(e.key===' '?'Enter':e.key));});
  function typed(t){{if(isTyped(t))mine=t;if(t.dataset&&t.dataset.nya&&t.dataset.nya!=='click')send(part(t).id,t.dataset.nya,isTyped(t)?fit(t):t.value);}
  surface.addEventListener('compositionstart',function(){{composing=true;});
  surface.addEventListener('compositionend',function(e){{composing=false;typed(e.target);});
  surface.addEventListener('input',function(e){{if(!e.isComposing)typed(e.target);});
  surface.addEventListener('focusout',function(e){{if(e.target===mine)mine=null;});
  surface.addEventListener('change',function(e){{if(!isTyped(e.target))return;mine=null;send(part(e.target).id,'left',fit(e.target));});
  surface.addEventListener('wheel',function(e){{if(e.ctrlKey)return;e.preventDefault();send('','wheel',at(e,surface),e.deltaMode===1?e.deltaY*40:e.deltaY);},{{passive:false});
  var touchY=null,touchAt='';
  surface.addEventListener('touchstart',function(e){{if(e.touches.length!==1){{touchY=null;return;}touchY=e.touches[0].clientY;touchAt=at(e.touches[0],surface);
    held=part(e.target);},{{passive:true});
  document.addEventListener('touchmove',function(e){{if(touchY===null||e.touches.length!==1)return;var y=e.touches[0].clientY;e.preventDefault();
    if(Math.abs(touchY-y)<1)return;send('','wheel',touchAt,touchY-y);touchY=y;},{{passive:false});
  document.addEventListener('touchend',function(){{touchY=null;if(held&&!held.id)held.remove();held=null;});
  var sized='';function resize(){{var d=document.documentElement;var v=d.clientWidth+','+d.clientHeight+(matchMedia('(pointer:coarse)').matches?',1':'');
    if(v===sized)return;sized=v;send('','resize',v);}
  window.addEventListener('resize',resize);cover();resize();
})();
";
