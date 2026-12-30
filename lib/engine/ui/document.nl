//! The presenter that writes an interface as a web page of real controls: a button is a `<button>`, a toggle a check
//! box, a panel a `<section>` the browser lays out itself. What a screen reader, a password manager and a keyboard know
//! of forms, they know of this page. `engine/ui/page` is the other one, which puts every widget where the layout has it.
//!
//! The page is one form and needs no script. A post is replayed as the pointer and the keys a person would have used, so
//! the program's own code decides what it does, as in a window. With `is_live` one small script sends each change to
//! `EVENT_PATH` as it happens; it adds nothing the form cannot do.
//!
//! Every element is named by the id the interface gave its widget, `WidgetDraw.state.id`, and never by where it stands.
//! So a page and the program mean the same widget after a line was put above it, and a page that has changed elsewhere
//! refuses nothing.
//!
//! ```nya
//! const Program := struct { interface: *mut Interface; state: *mut Todos; };
//! const PASSES: document.Passes(Program) = .{
//!     pass = input_pass,
//!     place = widget_place,
//!     pointed = widget_pointed,
//!     focus = widget_focus,
//!     leave = typing_leave,
//! };
//!
//! #http.Route.{ method = .post, path = "/" }
//! const todos_post := fn(exchange: *mut http.Exchange) -> Result(http.Status, error.Error) {
//!     let mut visit := clients.open(exchange)!;
//!     let posted := clients.checked(exchange, document.Posted.read(exchange))!;
//!     // First the page as this visitor has it. Until then the form is the last visitor's.
//!     interface.session_restore(&visit.browser.interface);
//!     page.reset();
//!     draw_pass(&mut application);
//!     _ = clients.checked(exchange, page.form.replay(PASSES, &mut application, &posted))!;
//!     input_pass(&mut application);
//!     visit.browser.interface = interface.session();
//!     clients.close(exchange, &visit)!;
//!     return .value(exchange.redirect("/"));
//! }
//! ```
//!
//! What the interface remembers of a visitor, `Browser`, and the program's own `State` travel in a sealed cookie, so the
//! server keeps neither. `Clients` opens and closes it, refuses a write from another site and a session older than one
//! it has seen, and counts who came lately and why a request was turned away.
//!
//! An upload has a form of its own behind the page's, which carries the file and where to return to. What is typed
//! elsewhere on the page never goes to the upload's route. `page_differences` lists where the markup departs from
//! nyangine's on purpose.
//!
//! What a document cannot show is a chart, an icon, a scrollbar, a layer and a clip: the browser scrolls and stacks by
//! itself, and the first two are left out of what is read aloud. A dropdown shows its list after a post. A colour is
//! picked without its alpha, which stays as it was.
scope document;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const event := scope "engine/event";
const hash := scope "std/hash";
const html := scope "std/html";
const http := scope "std/http";
const input := scope "engine/input";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const multipart := scope "std/http/multipart";
const present := scope "engine/ui/present";
const seal := scope "std/crypto/seal";
const secret := scope "std/crypto/secret";
const storage := scope "std/memory";
const style_sheet := scope "engine/ui/style_sheet";
const terminal := scope "std/terminal";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const ui := scope "engine/ui";
const .{ Clipboard, DEPTH_MAX } := scope "engine/ui/core";
const .{ attributes, css, script } := html;
const url := scope "std/url";
const .{ Rect } := scope "std/rect";

/// Of the elements of one page. The rest of a page around them is a few thousand bytes.
pub const BODY_BYTES_MAX: u64 = 262144;

/// A widget past this is drawn, and nothing it posts is replayed.
pub const WIDGETS_MAX: u64 = 1024;

/// A page posts at most two fields a widget, its press, its radio and its key.
pub const FIELDS_MAX: u64 = WIDGETS_MAX * 2 + 3;

/// The end a range control reaches.
pub const RANGE_MAX: u32 = 1000;

/// Where the script of a live page posts an `Event`. The program routes it to `Document.event` or `Page.event`.
pub const EVENT_PATH := "/event";

const PRESS_FIELD := "nya-press";
const RADIO_FIELD := "nya-radio";
const PRESS_ENTER := "enter";
const PAGE_BACK := "-back";
const PAGE_FORWARD := "-forward";

/// Read by `#http.Once`, so a page sent twice writes once.
const KEY_FIELD := "idempotency-key";

pub const UPLOAD_FILE_FIELD := "file";
pub const UPLOAD_RETURN_FIELD := "return";

/// What an upload may hold unless its route says otherwise.
pub const UPLOAD_BYTES_MAX: u64 = 4096;

/// The uploads of one page. One more is shown disabled.
pub const UPLOADS_MAX: u64 = 64;

const TITLE_BYTES_MAX: u64 = 127;
const METADATA_FIELD_BYTES_MAX: u64 = 1024;

/// Of a nonce and of a form's key.
const TOKEN_BYTES: u64 = 16;

const HEX_DIGITS := "0123456789abcdef";

/// The digits of a key in an element's name.
const KEY_DIGITS: u64 = 16;

const HASH_EMPTY: u64 = hash.fnv1a("".bytes());

// What a page was drawn with.

/// How a widget takes part in the form.
pub const Control := enum u8 {
    none;
    submit;
    text;
    range;
    check;
    radio;
    color;
    /// Posts its name with `-back` or `-forward` behind it, a page either way.
    scroll;
};

/// What a page calls a widget. The element is `w` and the sixteen digits of the key; the field that carries a value has the
/// same name, and beside it one of `k` and the same digits says what the page was sent with.
pub const Name := struct {
    /// The id of the element, and the name of the field it posts.
    id: String;
    /// What a person read on it, as a stamp. A press carries it, so a button whose words have changed since is not
    /// pressed.
    seen: String;
    key: u64;
    drawn: u64;
    /// It stands in a panel whose words are read aloud as they appear.
    is_announced: b8;
};

/// One widget as it was drawn.
const Row := struct {
    /// The widget's own id, or for a widget without one a key after the last that has one.
    key: u64;
    seen: u32;
    control: Control;
    /// Where a press reaches it.
    reach: Rect;
    /// The part that holds its value: a slider's track, a field's box.
    value_bounds: Rect;
    /// The value the page was sent with, so what comes back unchanged replays nothing.
    drawn: u64;
    /// 0 for a widget that takes no input.
    widget: u64;
    corner: f32x2;
    bytes_max: u64;
    /// Where it stands over the others, and what of them it lies over.
    layer: s32;
    cover: Cover;
    /// The place of its element among the parts of a document.
    part: u64 = 0;
    /// That element says already that it is covered.
    is_inert: b8 = false;
};

/// What a widget keeps the pointer from, of all that stands in a lower layer.
const Cover := enum u8 {
    nothing;
    /// What lies under it.
    beneath;
    /// The whole surface: the dimmed ground of a dialog.
    everything;
};

const cover_of := fn(widget: *present.WidgetDraw) -> Cover {
    return switch &widget.content {
        case .scrim: { .everything };
        case .panel(panel): { if panel.options.is_passive { .nothing } else { .beneath } };
        case _: { .nothing };
    };
};

/// The form of one upload, open, so that a key can still go into it.
const UploadForm := struct {
    key: u64;
    open: html.Safe;
};

/// A row that is pressed as a whole, whose words are the cells drawn after it, in `Form.row_text`.
const RowOpen := struct {
    id: String;
    nesting: u32;
};

/// The most bytes of cells a row that is pressed as a whole tells its button. What comes after is left out.
const ROW_WORDS_BYTES_MAX: u64 = 8192;

/// What the last pass drew, kept to read a post by.
pub const Form := struct {
    rows: Slice(*mut Row);
    count: u64 = 0;
    /// Past `count` by those that did not fit.
    drawn: u64 = 0;
    /// The last id of a widget's own, and how many without one came after it.
    key_last: u64 = 0;
    keyless: u64 = 0;
    /// What stands over the widgets at each depth of panels: the titles around them and, in a dialog, the words before
    /// them.
    said: u64[DEPTH_MAX + 1] = .{};
    said_depth: u32 = 0;
    /// The depth of the dialog that is being drawn, 0 outside of one.
    asking_depth: u32 = 0;
    /// The same of a panel whose words are read aloud.
    announcing_depth: u32 = 0;
    row_open: ?RowOpen = .none;
    /// The words of the cells of `row_open`, gathered in one buffer that every row uses again.
    row_text: text.Buffer;
    uploads: list.Fixed(UploadForm, UPLOADS_MAX) = .{};
    /// Uploads past `UPLOADS_MAX`.
    uploads_dropped: u64 = 0;
    /// Finds a row by its key without a pass over the rows: slot `key % KEY_SLOTS` and the next ones, where the row's number
    /// plus 1 stands in `slot_rows` and its key in `slot_keys`. 0 is a free slot.
    slot_keys: Slice(*mut u64);
    slot_rows: Slice(*mut u32);
};

/// Twice the rows, so a probe ends at the second slot or the third.
const KEY_SLOTS: u64 = WIDGETS_MAX * 2;

pub const Form.create := fn(
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Form, arena.OutOfMemory) {
    let mut form: Form = .{
        rows = memory.push_uninitialized(Row, WIDGETS_MAX, site)!,
        slot_keys = memory.push_uninitialized(u64, KEY_SLOTS, site)!,
        slot_rows = memory.push_uninitialized(u32, KEY_SLOTS, site)!,
        row_text = text.Buffer.create_capped(memory, ROW_WORDS_BYTES_MAX, site),
    };
    form.reset();
    return .value(form);
};

pub const Form.reset := fn(form: *mut Form) {
    form.count = 0;
    form.drawn = 0;
    form.key_last = 0;
    form.keyless = 0;
    form.said[0] = HASH_EMPTY;
    form.said_depth = 0;
    form.asking_depth = 0;
    form.announcing_depth = 0;
    form.row_open = .none;
    form.row_text.reset();
    form.uploads.clear();
    form.uploads_dropped = 0;
    storage.fill(form.slot_rows, 0);
};

/// Takes the widget into the form and returns what its element is called.
pub const Form.add := fn(form: *mut Form, widget: *present.WidgetDraw, control: Control, reach: Rect) -> Name {
    let key := form.key_next(widget);
    let seen := form.seen_next(widget);
    let row: Row = .{
        key,
        seen,
        control,
        reach,
        value_bounds = value_bounds_of(widget),
        drawn = value_of(widget),
        widget = widget.state.id,
        corner = .{ widget.bounds.x, widget.bounds.y },
        bytes_max = if let .field(field) := &widget.content { field.bytes_max } else { 0 },
        layer = widget.layer,
        cover = cover_of(widget),
    };
    form.drawn += 1;
    if form.count < form.rows.count {
        form.rows[form.count] = row;
        form.slot_add(key, form.count);
        form.count += 1;
        if let .upload(upload) := &widget.content and not widget.state.is_disabled {
            form.upload_add(key, upload);
        }
    }
    return .{
        id = f"w{key:0>16x}",
        seen = f"{seen:0>8x}",
        key,
        drawn = row.drawn,
        is_announced = form.announcing_depth > 0,
    };
};

/// A label, a rule and the second part of one widget have no id of their own. They count from the last that has one, so
/// a line put above a field does not become the field.
const Form.key_next := fn(form: *mut Form, widget: *present.WidgetDraw) -> u64 {
    let id := widget.state.id;
    if id != 0 and form.row_of(id) is .none {
        form.key_last = id;
        form.keyless = 0;
        return id;
    }
    form.keyless += 1;
    return hash.of_seeded(form.keyless, form.key_last);
};

/// Folds what a person reads at this widget into a stamp: its own words, the titles it stands under, and in a dialog what
/// was said before it. A clock elsewhere on the page changes none of them, and "Delete" under another question does.
const Form.seen_next := fn(form: *mut Form, widget: *present.WidgetDraw) -> u32 {
    let is_panel := widget.content is .panel(_);
    let depth := math.min(widget.nesting, convert.exact(u32, DEPTH_MAX));
    // A panel counts itself, and stands in the one around it.
    let around := if is_panel and depth > 0 { depth - 1 } else { depth };
    form.said_depth = math.min(form.said_depth, around);
    if form.asking_depth > around {
        form.asking_depth = 0;
    }
    if form.announcing_depth > around {
        form.announcing_depth = 0;
    }
    let words := widget.label.bytes();
    if let .panel(panel) := &widget.content {
        let outer := form.said[form.said_depth];
        // A panel between the two that was not drawn says nothing.
        for level in form.said_depth + 1 .. depth {
            form.said[level] = outer;
        }
        form.said[depth] = hash.fnv1a(words, outer);
        form.said_depth = depth;
        if panel.options.is_modal and form.asking_depth == 0 {
            form.asking_depth = depth;
        }
        if panel.options.is_announced and form.announcing_depth == 0 {
            form.announcing_depth = depth;
        }
    } else if form.asking_depth > 0 and widget.state.id == 0 {
        for level in form.asking_depth ..= form.said_depth {
            form.said[level] = hash.fnv1a(words, form.said[level]);
        }
    }
    let kind: u8[1] = .{ convert.exact(u8, meta.enum_value(widget.kind())) };
    let stamp := hash.fnv1a(words, hash.fnv1a(kind[..], form.said[form.said_depth]));
    return convert.truncate(u32, stamp ^ (stamp >> 32));
};

/// Called before each widget is written. A row that is pressed as a whole has no words of its own, so its button is
/// named by a hidden element behind its cells, and this is that element once they are all drawn.
pub const Form.row_words := fn(form: *mut Form, widget: *present.WidgetDraw) -> html.Safe {
    let .some(row) := form.row_open else {
        return html"";
    };
    let around := if widget.content is .panel(_) { math.max(widget.nesting, 1) - 1 } else { widget.nesting };
    if around < row.nesting or widget.content is .row(_) {
        let words := form.row_rest();
        form.row_open = .none;
        return words;
    }
    let more := if let .pair(pair) := &widget.content {
        f"{widget.label} {pair.value} {pair.unit}"
    } else if let .meter(meter) := &widget.content {
        f"{widget.label} {meter.value}"
    } else {
        widget.label
    };
    if more.count > 0 {
        let between := if form.row_text.view().count > 0 { ", " } else { "" };
        // Words past the budget are left out whole, and the buffer never holds half of a part.
        if form.row_text.bytes_left() >= between.count + more.count {
            _ = form.row_text.write(between);
            _ = form.row_text.write(more);
        }
    }
    return html"";
};

/// The words of the row the page ends with.
pub const Form.row_rest := fn(form: *Form) -> html.Safe {
    return if let .some(row) := &form.row_open {
        html"<span id=\"{row.id}-n\" hidden>{form.row_text.view()}</span>
"
    } else {
        html""
    };
};

/// Names the button of a row by the cells that follow.
pub const Form.row_begin := fn(form: *mut Form, name: *Name, widget: *present.WidgetDraw) -> html.Attributes {
    if not (widget.content is .row(_)) {
        return attributes"";
    }
    form.row_open = .some(.{ id = name.id, nesting = widget.nesting });
    form.row_text.reset();
    return attributes" aria-labelledby=\"{name.id}-n\"";
};

const Form.upload_add := fn(form: *mut Form, key: u64, upload: *present.UploadDraw) {
    let open := html"<form id=\"{upload_name(key)}\" method=\"post\" enctype=\"multipart/form-data\" action=\"{upload.action}\"><input type=\"hidden\" name=\"{UPLOAD_RETURN_FIELD}\" value=\"{upload.return_to}\">";
    if form.uploads.push(.{ key, open }) is .error(_) {
        form.uploads_dropped += 1;
    }
};

const upload_name := fn(key: u64) -> String {
    return f"nya-upload-{key:0>16x}";
};

const Form.has_upload := fn(form: *Form, key: u64) -> b8 {
    for upload in form.uploads.view() {
        if upload.key == key {
            return true;
        }
    }
    return false;
};

/// The forms of the page's uploads, to stand behind its own, since no form stands in another. Nothing for a page without
/// one. With `is_once` each has a key of its own.
pub const Form.upload_forms := fn(
    form: *Form,
    memory: *mut arena.Arena,
    is_once: b8,
) -> Result(html.Safe, union { entropy_unavailable; out_of_memory; }) {
    if form.uploads.count == 0 {
        return .value(html"");
    }
    // Each form is written once, from its open tag, its key and its end, and not into a copy of all those before it.
    let parts := memory.push_uninitialized(UploadPart, form.uploads.count)!;
    for index in 0 .. form.uploads.count {
        let upload := form.uploads.view()[index];
        let key := if is_once { key_field(token_random(memory)!) } else { html"" };
        parts[index] = .{ open = upload.open, key };
    }
    let forms := html.each(parts, fn(part) html"{part.open}{part.key}</form>");
    return .value(
        html"<div id=\"nya-uploads\" hidden>{forms}</div>
",
    );
};

/// The open tag of an upload's form and the key that goes into it.
const UploadPart := struct {
    open: html.Safe;
    key: html.Safe;
};

const value_bounds_of := fn(widget: *present.WidgetDraw) -> Rect {
    return if let .slider(slider) := &widget.content {
        slider.track
    } else if let .field(field) := &widget.content {
        field.bounds
    } else if let .color_picker(picker) := &widget.content {
        picker.field.bounds
    } else {
        .{}
    };
};

const value_of := fn(widget: *present.WidgetDraw) -> u64 {
    return if let .slider(slider) := &widget.content {
        u64.(range_place(slider.share))
    } else if let .field(field) := &widget.content {
        text_stamp(field_text(field))
    } else if let .color_picker(picker) := &widget.content {
        u64.(picker.value.to_u32())
    } else if let .toggle(choice) := &widget.content {
        if choice.is_on { 1 } else { 0 }
    } else if let .radio(choice) := &widget.content {
        if choice.is_on { 1 } else { 0 }
    } else if let .scrollbar(scrollbar) := &widget.content {
        u64.(meta.enum_value(scrollbar.axis))
    } else {
        0
    };
};

const text_stamp := fn(content: String) -> u64 {
    return hash.fnv1a(content.bytes());
};

/// A share as the place of a range control.
pub const range_place := fn(share: f32) -> u32 {
    return convert.saturate(u32, math.round(math.clamp(share, 0.0 ..= 1.0) * convert.exact(f32, RANGE_MAX)));
};

/// The text a page may hold for a field. A password is never sent back, so an unchanged one posts empty and replays
/// nothing.
pub const field_text := fn(field: *present.FieldDraw) -> String {
    return if field.is_masked { "" } else { field.content };
};

/// Says of a password that there is one, since its field is always sent empty.
pub const filled_attribute := fn(field: *present.FieldDraw) -> html.Attributes {
    return if field.is_masked and field.content.count > 0 { attributes" data-filled" } else { attributes"" };
};

/// What a screen reader calls a field: its label, or else its name, or else what stands in it while it is empty.
pub const field_name := fn(label: String, field: *present.FieldDraw) -> String {
    if label.count > 0 {
        return label;
    }
    return if field.name.count > 0 { field.name } else { field.placeholder };
};

/// The hidden fields a page's form begins with. The default button stands first, so the enter key in a field presses it
/// and not whichever button the page drew first.
const head_fields := fn(key: ?String) -> html.Safe {
    let enter := html"<button class=\"nya-enter\" name=\"{PRESS_FIELD}\" value=\"{PRESS_ENTER}\" tabindex=\"-1\" aria-hidden=\"true\"></button>
";
    return if let .some(given) := key { html"{enter}{key_field(given)}" } else { enter };
};

const key_field := fn(key: String) -> html.Safe {
    return html"<input type=\"hidden\" name=\"{KEY_FIELD}\" value=\"{key}\">
";
};

/// The attributes that make a button of this form press the widget it was drawn for.
pub const Name.press_attributes := fn(name: *Name) -> html.Attributes {
    return attributes" type=\"submit\" name=\"{PRESS_FIELD}\" value=\"{name.id}.{name.seen}\"";
};

/// A button over the strip of a scrollbar, which pages a list without a script too.
pub const page_button := fn(name: *Name, is_back: b8, label: String, place: html.Css) -> html.Safe {
    let way := if is_back { PAGE_BACK } else { PAGE_FORWARD };
    return html"<button id=\"{name.id}{way}\" class=\"nya-scroll-page\" type=\"submit\" name=\"{PRESS_FIELD}\" value=\"{name.id}{way}\" data-nya=\"click\" aria-label=\"{label}\" style=\"{place}\"></button>
";
};

/// Marks words the script reads out as they appear.
pub const Name.said_attribute := fn(name: *Name) -> html.Attributes {
    return if name.is_announced { attributes" data-said" } else { attributes"" };
};

/// The hidden field that says what a control was drawn with. A value that differs from it is what the person changed, and
/// a control without one was not on the page they saw.
pub const Name.drawn_field := fn(name: *Name) -> html.Safe {
    return html"<input type=\"hidden\" name=\"k{name.id[1..]}\" value=\"{name.drawn:0>16x}\">";
};

/// The file input and the button of an upload, wherever they stand on the page. By their `form` attribute both belong to
/// the upload's own form and not to the page's, and the browser itself posts it, script or not.
pub const Form.upload_controls := fn(
    form: *Form,
    name: *Name,
    widget: *present.WidgetDraw,
    upload: *present.UploadDraw,
    is_document: b8,
) -> html.Safe {
    let mut state := widget.state;
    state.is_disabled = not form.has_upload(name.key);
    let owner := upload_name(name.key);
    let id := if is_document { attributes" id=\"{name.id}-i\"" } else { attributes"" };
    let accept := if upload.accept.count > 0 { attributes" accept=\"{upload.accept}\"" } else { attributes"" };
    let shown := if is_document {
        state_attributes(&state)
    } else if state.is_disabled {
        attributes" disabled"
    } else {
        attributes""
    };
    return html"<input{id} form=\"{owner}\" type=\"file\" name=\"{UPLOAD_FILE_FIELD}\" aria-label=\"{widget.label}\"{accept}{shown}><button form=\"{owner}\" type=\"submit\"{shown}>{widget.label}</button>";
};

// Why a request is turned away.

pub const Refusal := enum u8 {
    /// The write came from a page of another site.
    cross_site;
    not_a_form;
    malformed;
    /// Two fields of one name, of which only one can be meant.
    field_repeated;
    too_many_fields;
    event_malformed;
    /// The page drew the widget and had no room to remember it.
    widget_unknown;
    /// An upload without a file, or with two.
    file_unclear;
    file_too_large;
    /// An upload that would lead the browser to another site.
    return_malformed;
    /// A write with a session older than one this visitor has shown since.
    session_replayed;
};

pub const Refusal.status := fn(refusal: Refusal) -> http.Status {
    return switch refusal {
        case .cross_site: { .forbidden };
        case .session_replayed: { .conflict };
        case .file_too_large: { .payload_too_large };
        case .event_malformed, .widget_unknown, .file_unclear: { .unprocessable_content };
        case .not_a_form, .malformed, .field_repeated, .too_many_fields, .return_malformed: { .bad_request };
    };
};

/// For the answer, so it says what was wrong and not what was sent.
pub const Refusal.detail := fn(refusal: Refusal) -> String {
    return switch refusal {
        case .cross_site: { "another site's page may not write here" };
        case .not_a_form: { "this route takes the form of its page" };
        case .malformed: { "the form cannot be read" };
        case .field_repeated: { "a field stands twice in the form" };
        case .too_many_fields: { "the form has more fields than a page can" };
        case .event_malformed: { "an event names an element of the page and has a value of its kind" };
        case .widget_unknown: { "the page has more widgets than it can take input for" };
        case .file_unclear: { "choose one file" };
        case .file_too_large: { "the file is too large" };
        case .return_malformed: { "an upload returns to a path of this site" };
        case .session_replayed: { "the session is older than one seen since, load the page again" };
    };
};

/// How reading or replaying a request fails. `Clients.checked` turns it into the answer.
pub const Refused := union {
    refused: Refusal;
    out_of_memory;
};

// Reading a post.

/// A form as it came back, before anything of it is believed.
pub const Posted := struct {
    press: ?String = .none;
    /// In the order of the page.
    #secret
    fields: Slice(*mut PostedField);
    /// Finds a field by its key: slot `key % POSTED_SLOTS` and the next ones hold the field's number plus 1, 0 is free.
    slots: Slice(*mut u32);
};

/// More than twice `FIELDS_MAX`, so a probe ends at the first slot or the second.
const POSTED_SLOTS: u64 = 4096;

/// What came back for one widget.
pub const PostedField := struct {
    key: u64 = 0;
    #secret
    value: ?String = .none;
    /// What the page was sent with, as `Row.drawn`.
    shown: ?u64 = .none;
    /// The radio of its group that is set.
    is_chosen: b8 = false;
};

/// Reads the exchange's body. What the page did not draw, a field of the program's own, is passed over.
@trace("ui.form.read")
pub const Posted.read := fn(exchange: *mut http.Exchange) -> Result(Posted, Refused) {
    let fields := switch exchange.request.form_fields(exchange.memory) {
        case .value(read): { read };
        case .error(.not_a_form): { return .error(.refused(.not_a_form)); };
        case .error(.malformed(_)): { return .error(.refused(.malformed)); };
        case .error(.out_of_memory): { return .error(.out_of_memory); };
    };
    if fields.count > FIELDS_MAX {
        return .error(.refused(.too_many_fields));
    }

    let mut press: ?String = .none;
    let mut radio: ?String = .none;
    let kept := exchange.memory.push_slice(PostedField, fields.count)!;
    let slots := exchange.memory.push_slice(u32, POSTED_SLOTS)!;
    let mut count: u64 = 0;
    for field in fields {
        if field.name == PRESS_FIELD {
            taken(&mut press, field.value)!;
        } else if field.name == RADIO_FIELD {
            taken(&mut radio, field.value)!;
            let .some(key) := key_after(field.value, "w") else {
                return .error(.refused(.malformed));
            };
            posted_place(kept, slots, &mut count, key).is_chosen = true;
        } else if let .some(key) := key_after(field.name, "w") {
            taken(&mut posted_place(kept, slots, &mut count, key).value, field.value)!;
        } else if let .some(key) := key_after(field.name, "k") {
            let place := posted_place(kept, slots, &mut count, key);
            if place.shown is .some(_) {
                return .error(.refused(.field_repeated));
            }
            let .some(shown) := key_read(field.value) else {
                return .error(.refused(.malformed));
            };
            place.shown = .some(shown);
        }
    }
    return .value(.{ press, fields = kept[..count], slots });
};

/// The entry of `key`, a new one where the form has not named it yet. One probe sequence over `slots`, which hold at most
/// `FIELDS_MAX` of their `POSTED_SLOTS`, so a body of any shape costs a step or two a field.
const posted_place := fn(
    kept: Slice(*mut PostedField),
    slots: Slice(*mut u32),
    count: *mut u64,
    key: u64,
) -> *mut PostedField
requires *count < kept.count
{
    let mut slot := key % slots.count;
    for _ in 0 .. slots.count {
        let held := u64.(slots[slot]);
        if held == 0 {
            break;
        }
        if kept[held - 1].key == key {
            return &mut kept[held - 1];
        }
        slot = (slot + 1) % slots.count;
    }
    let index := *count;
    kept[index].key = key;
    slots[slot] = convert.exact(u32, index + 1);
    *count += 1;
    return &mut kept[index];
};

/// The field of `key`, `.none` where the form had none.
const Posted.field_of := fn(posted: *Posted, key: u64) -> ?*PostedField {
    let mut slot := key % posted.slots.count;
    for _ in 0 .. posted.slots.count {
        let held := u64.(posted.slots[slot]);
        if held == 0 {
            return .none;
        }
        if posted.fields[held - 1].key == key {
            return .some(&posted.fields[held - 1]);
        }
        slot = (slot + 1) % posted.slots.count;
    }
    return .none;
};

const taken := fn(place: *mut ?String, value: String) -> Result(void, Refused) {
    if *place is .some(_) {
        return .error(.refused(.field_repeated));
    }
    *place = .some(value);
};

/// The key of an element's name after `prefix`, and only that: no sign, no space, nothing behind it.
const key_after := fn(name: String, prefix: String) -> ?u64 {
    return key_read(text.strip_prefix(name, prefix)?);
};

const key_read := fn(digits: String) -> ?u64 {
    return if digits.count == KEY_DIGITS { digits_read(digits) } else { .none };
};

/// Up to sixteen digits of base 16.
const digits_read := fn(digits: String) -> ?u64 {
    if digits.count == 0 or digits.count > KEY_DIGITS {
        return .none;
    }
    let mut number: u64 = 0;
    for byte in digits.bytes() {
        number = (number << 4) | u64.(text.hex_digit_value(u32.(*byte))?);
    }
    return .some(number);
};

/// The place of a range control, taken to the nearer end where it is past one. `.none` for what is no number.
const range_read := fn(value: String) -> ?u32 {
    let .value(place) := f64.parse(value) else {
        return .none;
    };
    if not math.is_finite(place) {
        return .none;
    }
    return .some(convert.saturate(u32, math.floor(math.clamp(place, 0.0 ..= convert.exact(f64, RANGE_MAX)))));
};

/// What the button that sent the form stands for.
pub const Press := union {
    enter;
    widget: Aim;
    back: u64;
    forward: u64;
};

/// The widget that was pressed, by its key, and what it said to who pressed it.
pub const Aim := struct {
    key: u64;
    seen: u32;
};

const press_read := fn(value: String) -> ?Press {
    if value == PRESS_ENTER {
        return .some(.enter);
    }
    if text.ends_with(value, PAGE_BACK) {
        return .some(.back(key_after(value[..value.count - PAGE_BACK.count], "w")?));
    }
    if text.ends_with(value, PAGE_FORWARD) {
        return .some(.forward(key_after(value[..value.count - PAGE_FORWARD.count], "w")?));
    }
    let dot := text.find(value, ".")?;
    let seen := digits_read(value[dot + 1..])?;
    if seen >> 32 != 0 {
        return .none;
    }
    return .some(.widget(.{ key = key_after(value[..dot], "w")?, seen = convert.truncate(u32, seen) }));
};

/// The row of the current page by its key, `.none` for one it did not draw. One probe sequence over the slots, which are
/// never more than half full.
const Form.row_of := fn(form: *Form, key: u64) -> ?u64 {
    let mut slot := key % KEY_SLOTS;
    for _ in 0 .. KEY_SLOTS {
        let held := u64.(form.slot_rows[slot]);
        if held == 0 {
            return .none;
        }
        if form.slot_keys[slot] == key {
            return .some(held - 1);
        }
        slot = (slot + 1) % KEY_SLOTS;
    }
    return .none;
};

/// Remembers that row `number` has `key`. Of two rows with one key the first stays the one `row_of` gives.
const Form.slot_add := fn(form: *mut Form, key: u64, number: u64) {
    let mut slot := key % KEY_SLOTS;
    for _ in 0 .. KEY_SLOTS {
        if form.slot_rows[slot] == 0 {
            form.slot_keys[slot] = key;
            form.slot_rows[slot] = convert.exact(u32, number + 1);
            return;
        }
        if form.slot_keys[slot] == key {
            return;
        }
        slot = (slot + 1) % KEY_SLOTS;
    }
};

/// Where a press reaches the row: the middle of its field or its track, or of the whole widget.
const Row.point := fn(row: *Row) -> f32x2 {
    return if row.control is .text or row.control is .color or row.control is .range {
        row.value_bounds.center()
    } else {
        row.reach.center()
    };
};

/// Whether the last pass drew something over the place the row is pressed at.
const Form.is_covered := fn(form: *Form, row: *Row) -> b8 {
    let point := row.point();
    for other in form.rows[..form.count] {
        let is_over := other.cover is .everything or (other.cover is .beneath and other.reach.contains(point));
        if other.layer > row.layer and is_over {
            return true;
        }
    }
    return false;
};

/// What lies over others: the layer and the reach of a row that keeps the pointer from what is below it.
const Coverer := struct {
    layer: s32;
    cover: Cover;
    reach: Rect;
};

/// The rows that cover something, apart from the others, and the highest layer among them.
const Coverers := struct {
    items: Slice(*Coverer);
    layer_max: s32;
};

const Coverers.is_over := fn(coverers: *Coverers, row: *Row) -> b8 {
    // Nothing stands higher than the highest, so most rows of a page are settled by one comparison.
    if row.layer >= coverers.layer_max {
        return false;
    }
    let point := row.point();
    for coverer in coverers.items {
        let is_over := coverer.cover is .everything or (coverer.cover is .beneath and coverer.reach.contains(point));
        if coverer.layer > row.layer and is_over {
            return true;
        }
    }
    return false;
};

const Form.coverers := fn(form: *Form, memory: *mut arena.Arena) -> Result(Coverers, arena.OutOfMemory) {
    let mut count: u64 = 0;
    for row in form.rows[..form.count] {
        count += if row.cover is .nothing { 0 } else { 1 };
    }
    let items := memory.push_uninitialized(Coverer, count)!;
    let mut next: u64 = 0;
    let mut layer_max: s32 = s32.minimum;
    for row in form.rows[..form.count] {
        if row.cover is .nothing {
            continue;
        }
        items[next] = .{ layer = row.layer, cover = row.cover, reach = row.reach };
        layer_max = math.max(layer_max, row.layer);
        next += 1;
    }
    return .value(.{ items, layer_max });
};

/// The widget's own id, `.none` where the page did not draw it or it takes no input.
pub const Form.widget_of := fn(form: *Form, key: u64) -> ?u64 {
    let widget := form.rows[form.row_of(key)?].widget;
    return if widget != 0 { .some(widget) } else { .none };
};

/// The same as `row_of`, `.none` too where the widget says something else than it said to who pressed it.
const Form.row_aimed := fn(form: *Form, aim: Aim) -> ?u64 {
    let number := form.row_of(aim.key)?;
    return if form.rows[number].seen == aim.seen { .some(number) } else { .none };
};

/// What was posted for a widget, without replaying anything: for a program that checks a form as a whole. `.none` where
/// the widget posted nothing or is no longer there.
pub const Form.posted_value := fn(form: *Form, posted: *Posted, widget: u64) -> ?String {
    if widget == 0 or form.row_of(widget) is .none {
        return .none;
    }
    let .some(field) := posted.field_of(widget) else {
        return .none;
    };
    return field.value;
};

/// Whether the form was sent by this widget's button, which still says what it said.
pub const Form.is_pressed := fn(form: *Form, posted: *Posted, widget: u64) -> b8 {
    let .some(.widget(aim)) := press_read(posted.press.or("")) else {
        return false;
    };
    let .some(number) := form.row_aimed(aim) else {
        return false;
    };
    return aim.key == widget and form.rows[number].control == .submit;
};

/// A file that was posted to the route of an upload.
pub const Upload := struct {
    /// As the browser sent it: a label to show, never a path to open.
    file_name: String;
    media_type: ?http.MediaType;
    #secret
    bytes: Slice(*u8);
    /// Where the browser goes afterwards, a path of this site.
    return_to: String;
};

/// The one file in the exchange's body. The form of an upload holds nothing else a person gave, and a field it does not
/// have is passed over. A route that takes more than its server's bound for a body raises that bound itself.
@trace("ui.upload.read")
pub const Upload.read := fn(
    exchange: *mut http.Exchange,
    bytes_max: u64 = UPLOAD_BYTES_MAX,
) -> Result(Upload, Refused) {
    let mut parts := switch exchange.request.multipart() {
        case .value(opened): { opened };
        case .error(.not_multipart): { return .error(.refused(.not_a_form)); };
        case .error(_): { return .error(.refused(.malformed)); };
    };
    let mut upload: ?Upload = .none;
    let mut return_to: ?String = .none;
    loop limit iterations multipart.PARTS_MAX + 1 {
        let part := switch parts.next() {
            case .value(.some(next)): { next };
            case .value(.none): { break; };
            case .error(_): { return .error(.refused(.malformed)); };
        };
        if part.name == UPLOAD_RETURN_FIELD {
            let .value(path) := text.from_utf8(part.body) else {
                return .error(.refused(.return_malformed));
            };
            taken(&mut return_to, path)!;
        }
        // An input nobody chose a file in posts an empty part without a name.
        if part.name != UPLOAD_FILE_FIELD or part.file_name.or("").count == 0 {
            continue;
        }
        if upload is .some(_) {
            return .error(.refused(.file_unclear));
        }
        if part.body.count > bytes_max {
            return .error(.refused(.file_too_large));
        }
        upload = .some(
            .{ file_name = part.file_name.or(""), media_type = part.media_type, bytes = part.body, return_to = "" },
        );
    }
    let .some(found) := upload else {
        return .error(.refused(.file_unclear));
    };
    let path := return_to.or("");
    if not http.path_is_local(path) {
        return .error(.refused(.return_malformed));
    }
    return .value(
        .{ file_name = found.file_name, media_type = found.media_type, bytes = found.bytes, return_to = path },
    );
};

// Replaying a post.

/// How a replay runs the program's interface.
pub const Passes := struct(Program: type) {
    /// One input pass. Focus and a caret settle between passes, as they do between the frames of a person.
    pass: fn(application: *mut Program);
    /// An input pass that says where the widget now has the corner of its bounds, `.none` where it is not placed.
    place: fn(application: *mut Program, widget: u64) -> ?f32x2;
    /// An input pass, and then `interface.pointed_take`: whether the widget would take a press where the pointer is.
    pointed: fn(application: *mut Program, widget: u64) -> b8;
    /// Gives the focus to a widget, `interface.focus_set`: a key of the browser acts on what has the browser's focus.
    focus: fn(application: *mut Program, widget: u64);
    /// The person has left the field they typed in, `interface.typing_end`. The next pass takes a number that was typed.
    leave: fn(application: *mut Program);
};

pub const Outcome := enum u8 {
    replayed;
    /// What was pressed is gone or says something else since, so nothing was pressed. The answer shows the page as it is.
    stale;
};

const pointer_moved := fn(position: f32x2) {
    input.event_apply(&event.Event.{ kind = .mouse_moved(.{ position, delta = .{ 0.0, 0.0 } }) });
};

const button_set := fn(position: f32x2, is_down: b8) {
    let press: event.Press = .{ button = .left, position };
    input.event_apply(&event.Event.{ kind = if is_down { .mouse_down(press) } else { .mouse_up(press) } });
};

/// Why a page's press or text was turned away. It is logged, and the answer shows the page as it is.
const Stale := enum u8 {
    /// The page has no such widget any more.
    gone;
    /// It says something else than the person read.
    changed;
    /// A dialog, a list or a window lies over it.
    covered;
};

const stale := fn(reason: Stale, key: u64) -> Outcome {
    log.count("ui.form.stale", 1);
    log.info("an input of a page was turned away", .{ reason, widget = key });
    return .stale;
};

/// An input pass with the pointer away. Where an open list lies is known only from the input pass before, and after
/// `Interface.session_restore` there was none.
const lists_settle := fn($passes: Passes($Program), application: *mut Program) {
    pointer_park();
    passes.pass(application);
};

/// Moves the pointer to a place of the widget, and answers whether a press there would be the widget's. Where it would be
/// that of something that lies over it, nothing is to be pressed.
const Row.is_reached := fn(row: *Row, $passes: Passes($Program), application: *mut Program, point: f32x2) -> b8 {
    pointer_moved(point);
    if passes.pointed(application, row.widget) {
        return true;
    }
    pointer_park();
    _ = stale(.covered, row.key);
    return false;
};

/// A press a pass reads later, since a pass takes one press.
pub const click := fn(position: f32x2) {
    pointer_moved(position);
    button_set(position, true);
    button_set(position, false);
};

/// The pointer away from every widget.
const pointer_park := fn() {
    pointer_moved(.{ -1.0, -1.0 });
};

pub const wheel := fn(position: f32x2, notches: f32) {
    pointer_moved(position);
    input.event_apply(&event.Event.{ kind = .mouse_wheel(.{ amount = .{ 0.0, notches }, position }) });
};

const key_set := fn(key: input.Key, is_down: b8, modifiers: input.Modifiers = .{}) {
    let stroke: event.Key = .{ key, place = key, modifiers };
    input.event_apply(&event.Event.{ kind = if is_down { .key_down(stroke) } else { .key_up(stroke) } });
};

pub const key_tap := fn(key: input.Key, modifiers: input.Modifiers) {
    key_set(key, true, modifiers);
    key_set(key, false, modifiers);
};

/// Held through a pass of its own, or the next press of the same key would find it still down.
const key_pressed := fn(
    $passes: Passes($Program),
    application: *mut Program,
    key: input.Key,
    modifiers: input.Modifiers,
) {
    key_set(key, true, modifiers);
    passes.pass(application);
    key_set(key, false);
};

/// Puts `value` in place of a field's line, and with `is_submitted` presses enter in it.
pub const text_replace := fn(
    $passes: Passes($Program),
    application: *mut Program,
    bounds: Rect,
    value: String,
    is_submitted: b8,
) {
    click(bounds.center());
    passes.pass(application);
    key_pressed(passes, application, .a, .{ .left_control });
    if value.count > 0 {
        input.event_apply(&event.Event.{ kind = .text_typed(value) });
        passes.pass(application);
    } else {
        key_pressed(passes, application, .delete, .{});
    }
    if is_submitted {
        key_pressed(passes, application, .enter, .{});
    }
};

/// Drags a slider to a place of its range control. The button stays down for a pass, since a slider writes its value only
/// while it is held.
pub const slide := fn($passes: Passes($Program), application: *mut Program, track: Rect, place: u32) {
    let share := convert.exact(f32, math.min(place, RANGE_MAX)) / convert.exact(f32, RANGE_MAX);
    let position: f32x2 = .{ track.x + track.width * share, track.y + track.height * 0.5 };
    pointer_moved(position);
    button_set(position, true);
    passes.pass(application);
    button_set(position, false);
};

/// Types a posted colour into the picker's field, and answers whether there was anything to type. The control has no
/// alpha, so the picker's own follows the six digits, or a colour would turn opaque.
const color_replace := fn(
    $passes: Passes($Program),
    application: *mut Program,
    bounds: Rect,
    drawn: u64,
    value: String,
) -> Result(b8, Refused) {
    let .some(posted) := color_read(value) else {
        return .error(.refused(.event_malformed));
    };
    let code := convert.exact(u32, drawn);
    if posted == code >> 8 {
        return .value(false);
    }
    let alpha := code & 0xFF;
    let typed := if alpha == 0xFF { value } else { f"{value}{alpha:0>2x}" };
    text_replace(passes, application, bounds, typed, true);
    return .value(true);
};

/// `#rrggbb` as its three bytes.
const color_read := fn(value: String) -> ?u32 {
    let digits := text.strip_prefix(value, "#")?;
    if digits.count != 6 {
        return .none;
    }
    let mut code: u32 = 0;
    for byte in digits.bytes() {
        code = (code << 4) | u32.(text.hex_digit_value(u32.(*byte))?);
    }
    return .some(code);
};

/// Scrolls one page: the thumb is as long to its strip as the view is to the content, so a drag by its own length is one
/// view, and it stops at either end as a hand's does.
const page_scroll := fn($passes: Passes($Program), application: *mut Program, thumb: Rect, axis: u64, is_back: b8) {
    let from := thumb.center();
    let length := if axis == meta.enum_value(present.Axis.down) { thumb.height } else { thumb.width };
    let step := if is_back { -length } else { length };
    let to: f32x2 = if axis == meta.enum_value(present.Axis.down) {
        .{ from.x, from.y + step }
    } else {
        .{ from.x + step, from.y }
    };
    pointer_moved(from);
    button_set(from, true);
    passes.pass(application);
    pointer_moved(to);
    button_set(to, false);
};

/// `bounds`, a part of the widget as it was drawn, moved by as much as the widget has moved since: an earlier step of the
/// same post may have made the layout above it longer.
const Form.aimed := fn(
    form: *Form,
    $passes: Passes($Program),
    application: *mut Program,
    number: u64,
    bounds: Rect,
    has_moved: b8,
) -> Rect {
    let row := &form.rows[number];
    if not has_moved or row.widget == 0 {
        return bounds;
    }
    let .some(corner) := passes.place(application, row.widget) else {
        return bounds;
    };
    let moved := corner - row.corner;
    return .{ x = bounds.x + moved.x, y = bounds.y + moved.y, width = bounds.width, height = bounds.height };
};

/// Does what the form says with the pointer and the keys: first every value the person changed, in the order of the page,
/// then the press. The press itself is left for the caller's next input pass, which reads it.
///
/// A value counts as changed where it differs from what the page was sent with and from what stands there now, so an old
/// page takes back nothing that has changed since. What was meant for a widget that is gone, says something else or lies
/// under a dialog, a list or a window reaches nothing, and the outcome is `.stale`.
///
/// The last pass has to be a draw pass of this visitor, after `Interface.session_restore`: the form is what it drew.
@trace("ui.form.replay")
pub const Form.replay := fn(
    form: *Form,
    $passes: Passes($Program),
    application: *mut Program,
    posted: *Posted,
) -> Result(Outcome, Refused) {
    // Before anything is touched, so a forged press changes no value either.
    let mut press: ?Press = .none;
    if let .some(value) := posted.press {
        press = press_read(value);
        if press is .none {
            return .error(.refused(.malformed));
        }
    }

    let mut entered: ?u64 = .none;
    let mut has_moved := false;
    let mut outcome: Outcome = .replayed;
    lists_settle(passes, application);
    for field in posted.fields {
        let .some(number) := form.row_of(field.key) else {
            continue;
        };
        let row := &form.rows[number];
        let shown := field.shown.or(row.drawn);
        switch row.control {
            case .text: {
                let .some(given) := field.value else {
                    continue;
                };
                let kept := text.truncate(given, row.bytes_max);
                let stamp := text_stamp(kept);
                if stamp == shown {
                    continue;
                }
                entered = .some(number);
                if stamp == row.drawn {
                    continue;
                }
                let bounds := form.aimed(passes, application, number, row.value_bounds, has_moved);
                if not row.is_reached(passes, application, bounds.center()) {
                    outcome = .stale;
                    continue;
                }
                text_replace(passes, application, bounds, kept, false);
                passes.leave(application);
                has_moved = true;
            };
            case .range: {
                let .some(place) := range_read(field.value.or("")) else {
                    continue;
                };
                if u64.(place) == shown or u64.(place) == row.drawn {
                    continue;
                }
                let track := form.aimed(passes, application, number, row.value_bounds, has_moved);
                if not row.is_reached(passes, application, track.center()) {
                    outcome = .stale;
                    continue;
                }
                slide(passes, application, track, place);
                has_moved = true;
            };
            case .check, .radio: {
                // An unchecked box posts nothing but what it was drawn with, and an unchecked radio is never what was
                // pressed.
                let is_on := if row.control == .check { field.value is .some(_) } else { field.is_chosen };
                if is_on == (shown != 0) or is_on == (row.drawn != 0) or (row.control == .radio and not is_on) {
                    continue;
                }
                let point := form.aimed(passes, application, number, row.reach, has_moved).center();
                if not row.is_reached(passes, application, point) {
                    outcome = .stale;
                    continue;
                }
                click(point);
                passes.pass(application);
                has_moved = true;
            };
            case .color: {
                let .some(given) := field.value else {
                    continue;
                };
                if color_read(given).or(0) == convert.truncate(u32, shown) >> 8 {
                    continue;
                }
                // Nobody can type here, so a colour that is none is a browser's own fault, and the rest still counts.
                let bounds := form.aimed(passes, application, number, row.value_bounds, has_moved);
                if not row.is_reached(passes, application, bounds.center()) {
                    outcome = .stale;
                    continue;
                }
                if color_replace(passes, application, bounds, row.drawn, given).or(false) {
                    has_moved = true;
                }
            };
            case .none, .submit, .scroll: {
            };
        }
    }

    let .some(pressed) := press else {
        return .value(outcome);
    };
    switch pressed {
        case .enter: {
            // The browser does not say in which field, so it is the last one that changed.
            let .some(number) := entered else {
                return .value(outcome);
            };
            let row := &form.rows[number];
            let point := form.aimed(passes, application, number, row.value_bounds, has_moved).center();
            if not row.is_reached(passes, application, point) {
                return .value(.stale);
            }
            click(point);
            passes.pass(application);
            key_pressed(passes, application, .enter, .{});
        };
        case .widget(aim): {
            let .some(number) := form.row_aimed(aim) else {
                return .value(form.missed(aim.key));
            };
            let row := &form.rows[number];
            if row.control == .submit {
                let point := form.aimed(passes, application, number, row.reach, has_moved).center();
                if not row.is_reached(passes, application, point) {
                    return .value(.stale);
                }
                click(point);
            }
        };
        case .back(key), .forward(key): {
            let turned := form.page_turn(passes, application, key, pressed is .back(_), has_moved);
            return .value(if turned is .stale { turned } else { outcome });
        };
    }
    return .value(outcome);
};

/// A row of this key is there and says something else, or there is none.
const Form.missed := fn(form: *Form, key: u64) -> Outcome {
    return stale(if form.row_of(key) is .some(_) { .changed } else { .gone }, key);
};

const Form.page_turn := fn(
    form: *Form,
    $passes: Passes($Program),
    application: *mut Program,
    key: u64,
    is_back: b8,
    has_moved: b8,
) -> Outcome {
    let .some(number) := form.row_of(key) else {
        return form.missed(key);
    };
    let row := &form.rows[number];
    if row.control == .scroll {
        // A scrollbar is no widget the interface could name, so the page that was drawn decides.
        if form.is_covered(row) {
            return stale(.covered, key);
        }
        page_scroll(
            passes,
            application,
            form.aimed(passes, application, number, row.reach, has_moved),
            row.drawn,
            is_back,
        );
    }
    return .replayed;
};

// A live event.

pub const EventKind := enum u8 {
    /// `x,y` from the corner of the element, or nothing for its middle, as a key presses it.
    click;
    /// A check box or a radio, `true` or `false`.
    change;
    /// A range control, 0 to `RANGE_MAX`.
    input;
    /// What a field holds while it is typed into.
    text;
    /// The same once the person has left the field, which is when a number that was typed counts.
    left;
    /// Enter in a field, with its text.
    submit;
    /// `#rrggbb`.
    color;
    // Of a `Page` alone.
    /// `x,y,pixels`.
    wheel;
    /// The browser's name of a key, `Shift+` before it, or `Control+c` and `Control+x`, on the widget that has the browser's focus.
    key;
    /// What the browser's clipboard holds, for the widget with the browser's focus.
    paste;
    /// `width,height`, and `,1` for a finger.
    resize;
};

/// What the script of a live page posts. `exchange.body(document.Event)` reads it, strictly.
pub const Event := struct {
    /// Of the page, for a program with more than one.
    path: String = "";
    /// The name of an element, with a dot and what it said behind it where it is pressed.
    id: String = "";
    event: EventKind = .click;
    #secret
    value: String = "";
};

/// The key of the widget it is aimed at, whether the event says what the widget said or not.
pub const Event.key := fn(posted: *Event) -> Result(u64, Refused) {
    let name := posted.id[..text.find(posted.id, ".").or(posted.id.count)];
    return if let .some(key) := key_after(name, "w") { .value(key) } else { .error(.refused(.event_malformed)) };
};

/// Two or three numbers with commas between them, all finite. The third is 0 where there is none.
pub const numbers_read := fn(value: String) -> ?f32x3 {
    let mut numbers: f32x3 = .{ 0.0, 0.0, 0.0 };
    let mut rest := value;
    for lane in 0 .. 3 {
        let comma := text.find(rest, ",");
        let .value(number) := f32.parse(rest[..comma.or(rest.count)]) else {
            return .none;
        };
        if not math.is_finite(number) {
            return .none;
        }
        numbers[lane] = number;
        let .some(at) := comma else {
            return if lane == 0 { .none } else { .some(numbers) };
        };
        rest = rest[at + 1..];
    }
    return .none;
};

pub const Event.place := fn(posted: *Event) -> Result(u32, Refused) {
    return if let .some(place) := range_read(posted.value) {
        .value(place)
    } else {
        .error(.refused(.event_malformed))
    };
};

/// An event aimed at a widget, as a page of either presenter sends it. One whose widget is gone, and a press of one that
/// says something else since or lies under a dialog, a list or a window, does nothing, and the answer shows what there is
/// now.
///
/// The last pass has to be a draw pass of this visitor, after `Interface.session_restore`: the form is what it drew.
pub const Form.event := fn(
    form: *Form,
    $passes: Passes($Program),
    application: *mut Program,
    posted: *Event,
) -> Result(Outcome, Refused) {
    lists_settle(passes, application);
    if posted.event == .click {
        return form.click_event(passes, application, posted);
    }
    let key := posted.key()!;
    let .some(number) := form.row_of(key) else {
        return form.event_missed(key);
    };
    let row := &form.rows[number];
    let is_as_seen := if let .some(.widget(aim)) := press_read(posted.id) { aim.seen == row.seen } else { false };
    switch posted.event {
        case .change: {
            let is_on := posted.value == "true";
            if not is_on and posted.value != "false" {
                return .error(.refused(.event_malformed));
            }
            if not is_as_seen {
                return .value(stale(.changed, key));
            }
            let was_on := row.drawn != 0;
            if (row.control == .check and is_on != was_on) or (row.control == .radio and is_on and not was_on) {
                if not row.is_reached(passes, application, row.point()) {
                    return .value(.stale);
                }
                click(row.point());
            }
        };
        case .input: {
            let place := posted.place()!;
            if row.control == .range {
                if not row.is_reached(passes, application, row.point()) {
                    return .value(.stale);
                }
                slide(passes, application, row.value_bounds, place);
            }
        };
        case .text, .submit, .left: {
            // What was typed is kept in any case. Enter does something, so it asks for the field as it was seen.
            if row.control == .text {
                let kept := text.truncate(posted.value, row.bytes_max);
                // The page has often sent it already, letter by letter. A field that is empty may be a password.
                if posted.event == .left and kept.count > 0 and text_stamp(kept) == row.drawn {
                    return .value(.replayed);
                }
                if not row.is_reached(passes, application, row.point()) {
                    return .value(.stale);
                }
                text_replace(passes, application, row.value_bounds, kept, posted.event == .submit and is_as_seen);
                if posted.event == .left {
                    passes.leave(application);
                }
            }
        };
        case .color: {
            if row.control == .color {
                if not row.is_reached(passes, application, row.point()) {
                    return .value(.stale);
                }
                _ = color_replace(passes, application, row.value_bounds, row.drawn, posted.value)!;
            }
        };
        case .click, .wheel, .key, .paste, .resize: {
            return .error(.refused(.event_malformed));
        };
    }
    return .value(.replayed);
};

/// A widget past the last row was drawn and cannot be told from one that is gone.
const Form.event_missed := fn(form: *Form, key: u64) -> Result(Outcome, Refused) {
    if form.drawn > form.count and form.row_of(key) is .none {
        return .error(.refused(.widget_unknown));
    }
    return .value(form.missed(key));
};

const Form.click_event := fn(
    form: *Form,
    $passes: Passes($Program),
    application: *mut Program,
    posted: *Event,
) -> Result(Outcome, Refused) {
    let .some(press) := press_read(posted.id) else {
        return .error(.refused(.event_malformed));
    };
    let mut offset: ?f32x3 = .none;
    if posted.value.count > 0 {
        offset = numbers_read(posted.value);
        if offset is .none {
            return .error(.refused(.event_malformed));
        }
    }
    let aim := switch press {
        case .widget(found): { found };
        case .back(key), .forward(key): {
            return .value(form.page_turn(passes, application, key, press is .back(_), false));
        };
        case .enter: { return .error(.refused(.event_malformed)); };
    };
    let .some(number) := form.row_aimed(aim) else {
        return form.event_missed(aim.key);
    };
    let row := &form.rows[number];
    if row.control == .submit {
        // Where the pointer was on it, wherever it stands by now. Its middle, where that is covered or no pointer was.
        let point := row.corner + offset.or(.{ -1.0, -1.0, 0.0 }).xy;
        let aimed_at := if row.reach.contains(point) { point } else { row.reach.center() };
        if not row.is_reached(passes, application, aimed_at) {
            return .value(.stale);
        }
        click(aimed_at);
    }
    return .value(.replayed);
};

// Who is looking.

pub const VIEWPORT_DEFAULT: f32x2 = .{ 640.0, 480.0 };
pub const VIEWPORT_MIN: f32 = 240.0;
pub const VIEWPORT_MAX: f32 = 4096.0;

/// What a browser says of its window without a script, once it was asked to.
pub const CLIENT_HINTS := "Sec-CH-Viewport-Width, Sec-CH-Viewport-Height, Sec-CH-UA-Mobile";

/// What the interface remembers of one visitor between two requests. The cookie carries of its toasts the newest alone.
pub const Browser := struct {
    interface: ui.Session = .{};
    /// In CSS pixels, 0 until the browser told.
    width: u16 = 0;
    height: u16 = 0;
    /// 1 for a finger.
    coarse: u32 = 0;
};

/// The size the interface is laid out at.
pub const Browser.viewport := fn(browser: *Browser) -> f32x2 {
    return .{ side(browser.width, VIEWPORT_DEFAULT.x), side(browser.height, VIEWPORT_DEFAULT.y) };
};

const side := fn(told: u16, fallback: f32) -> f32 {
    return if told == 0 { fallback } else { math.clamp(convert.exact(f32, told), VIEWPORT_MIN ..= VIEWPORT_MAX) };
};

pub const Browser.is_coarse := fn(browser: *Browser) -> b8 {
    return browser.coarse != 0;
};

/// Takes a size the browser reported, within the bounds a page may ask for.
pub const Browser.resize := fn(browser: *mut Browser, size: f32x2, is_coarse: b8)
requires size.x > 0.0 and size.y > 0.0
{
    browser.width = side_kept(size.x);
    browser.height = side_kept(size.y);
    browser.coarse = if is_coarse { 1 } else { 0 };
};

const side_kept := fn(size: f32) -> u16 {
    return convert.saturate(u16, math.floor(math.clamp(size, VIEWPORT_MIN ..= VIEWPORT_MAX)));
};

/// Takes what the request's own headers say, so the first page is laid out at the browser's size before a script ran.
pub const Browser.hint := fn(browser: *mut Browser, request: *http.Request) {
    if let .some(width) := hint_read(request.header("Sec-CH-Viewport-Width")) {
        browser.width = width;
    }
    if let .some(height) := hint_read(request.header("Sec-CH-Viewport-Height")) {
        browser.height = height;
    }
    // A phone's browser is a finger's. A desktop's leaves what its script has reported.
    if request.header("Sec-CH-UA-Mobile").or("") == "?1" {
        browser.coarse = 1;
    }
};

const hint_read := fn(value: ?String) -> ?u16 {
    let .value(size) := f32.parse(value?) else {
        return .none;
    };
    return if math.is_finite(size) and size > 0.0 { .some(side_kept(size)) } else { .none };
};

/// The clipboard of the browser that is being answered, in place of the server's own. The program's passes give it to the
/// interface as `Input.{ clipboard = .some(shown.clipboard()) }`. What is copied goes out with the answer to the event
/// that copied it, and with no other.
pub const Board := struct {
    pasted: String = "";
    copied: text.Buffer;
};

pub const Board.create := fn(memory: *mut arena.Arena) -> Board {
    return .{ copied = text.Buffer.create(memory) };
};

/// Before an event is replayed, so nobody is given what the visitor before them copied.
pub const Board.begin := fn(board: *mut Board, pasted: String) {
    board.pasted = pasted;
    board.copied.reset();
};

pub const Board.clipboard := fn(board: *mut Board) -> Clipboard {
    return .{ pasted = board.pasted, copied = .some(&mut board.copied) };
};

/// The element the script hands to the browser's clipboard. Nothing where nothing was copied.
pub const Board.copied_take := fn(board: *mut Board) -> html.Safe {
    let words := board.copied.view();
    let element := if words.count > 0 { html"<div id=\"nya-copied\" hidden>{words}</div>
" } else { html"" };
    board.begin("");
    return element;
};

/// Why a visitor started with nothing.
pub const Fresh := enum u8 {
    no_cookie;
    /// Two cookies of the name, of which a stranger may have set one.
    cookie_repeated;
    cookie_malformed;
    /// Another program's, or changed on the way.
    cookie_refused;
    cookie_expired;
    /// Of a version whose state had another shape.
    cookie_outdated;
    /// Older than one the visitor has shown since. Only a request that writes nothing starts anew with one.
    cookie_replayed;
};

/// How many visitors are told apart. The one longest gone makes room for the next, and is forgotten.
pub const CLIENTS_MAX: u64 = 1024;

/// A visitor counts as here for this long after a request.
pub const CLIENT_SECONDS: s64 = 300;

/// How many scrolled panels the cookie remembers. One more opens at its top.
const SCROLLS_SEALED: u64 = 4;

/// Where a session stands among those its visitor was given.
const Stamp := struct {
    serial: u64 = 0;
    sealed: time.Instant = .{};
};

const Stamp.is_before := fn(stamp: *Stamp, other: *Stamp) -> b8 {
    // Two answers that were made at once give one serial, and the time tells them apart.
    return stamp.serial < other.serial or (stamp.serial == other.serial and stamp.sealed < other.sealed);
};

/// One visitor in the table, which is a pool of places of `CLIENTS_MAX`. The links name a place by its number plus 1, and 0
/// is none: the visitors stand in a line by the time they came, and in a chain of their bucket.
const Seen := struct {
    client: u64 = 0;
    seen: time.Instant = .{};
    /// The newest session the visitor has shown. One that was only given may have been lost on its way, so it does not
    /// count until it comes back.
    newest: Stamp = .{};
    /// The visitor seen just before, the one just after, and the next of the bucket.
    older: u32 = 0;
    newer: u32 = 0;
    chain: u32 = 0;
    /// Counted in `ClientsTable.recent`.
    is_recent: b8 = false;
};

pub const ClientsStatistics := struct {
    /// Seen in the last `CLIENT_SECONDS`.
    clients: u64 = 0;
    requests: u64 = 0;
    /// Sessions of a visitor the table does not hold, so nobody could tell whether they were the newest.
    unjudged: u64 = 0;
    fresh: u64[meta.values(Fresh).count] = .{};
    refused: u64[meta.values(Refusal).count] = .{};
    last_refusal: ?Refusal = .none;
    last_refused: time.Instant = .{};
};

/// Twice the places, so a bucket holds one visitor or two.
const CLIENT_BUCKETS: u64 = CLIENTS_MAX * 2;

/// The visitors by the number they were drawn with, and in the order they came, so that finding one, making room by the
/// one longest gone and counting who came lately each take a few steps and not a pass over the table.
const ClientsTable := struct {
    seen: Seen[CLIENTS_MAX] = .{};
    count: u64 = 0;
    /// Places used at least once, and the places given back, chained by `Seen.chain`.
    used: u64 = 0;
    free: u32 = 0;
    buckets: u32[CLIENT_BUCKETS] = .{};
    longest_gone: u32 = 0;
    last_seen: u32 = 0;
    /// The first of the line that came within `CLIENT_SECONDS`, and how many have since.
    recent_first: u32 = 0;
    recent: u64 = 0;
    statistics: ClientsStatistics = .{};
};

const link_to := fn(place: u64) -> u32 {
    return convert.exact(u32, place + 1);
};

/// Whether the visitor was seen at `instant` or after.
const Seen.is_since := fn(seen: *Seen, instant: time.Instant) -> b8 {
    return (seen.seen - instant).nanoseconds() >= 0;
};

/// The place of `client`, `.none` for one the table does not hold.
const ClientsTable.place_of := fn(table: *ClientsTable, client: u64) -> ?u64 {
    let mut link := table.buckets[client % CLIENT_BUCKETS];
    while link != 0 limit iterations CLIENTS_MAX {
        let place := u64.(link) - 1;
        if table.seen[place].client == client {
            return .some(place);
        }
        link = table.seen[place].chain;
    }
    return .none;
};

const ClientsTable.newest := fn(table: *ClientsTable, client: u64) -> ?Stamp {
    let place := table.place_of(client)?;
    return .some(table.seen[place].newest);
};

/// Takes the visitor out of the line, its bucket and the count of who came lately, and gives its place back.
const ClientsTable.forget := fn(table: *mut ClientsTable, place: u64) {
    let gone := table.seen[place];
    let link := link_to(place);
    if gone.older != 0 {
        table.seen[u64.(gone.older) - 1].newer = gone.newer;
    } else {
        table.longest_gone = gone.newer;
    }
    if gone.newer != 0 {
        table.seen[u64.(gone.newer) - 1].older = gone.older;
    } else {
        table.last_seen = gone.older;
    }

    let bucket := gone.client % CLIENT_BUCKETS;
    if table.buckets[bucket] == link {
        table.buckets[bucket] = gone.chain;
    } else {
        let mut before := table.buckets[bucket];
        while before != 0 limit iterations CLIENTS_MAX {
            let at := &mut table.seen[u64.(before) - 1];
            if at.chain == link {
                at.chain = gone.chain;
                break;
            }
            before = at.chain;
        }
    }

    if table.recent_first == link {
        table.recent_first = gone.newer;
    }
    if gone.is_recent {
        table.recent -= 1;
    }
    table.seen[place].chain = table.free;
    table.free = link;
    table.count -= 1;
};

/// Counts out of those who came lately the ones that came before `lately`, from the long gone end of the line.
const ClientsTable.recent_trim := fn(table: *mut ClientsTable, lately: time.Instant) {
    while table.recent_first != 0 limit iterations CLIENTS_MAX {
        let first := &mut table.seen[u64.(table.recent_first) - 1];
        if first.is_since(lately) {
            break;
        }
        first.is_recent = false;
        table.recent -= 1;
        table.recent_first = first.newer;
    }
};

/// Puts the visitor last in the line. There is room: a full table made it by `forget` of the one longest gone.
const ClientsTable.remember := fn(table: *mut ClientsTable, client: u64, now: time.Instant, newest: Stamp) {
    let place := if table.free != 0 {
        let given_back := u64.(table.free) - 1;
        table.free = table.seen[given_back].chain;
        given_back
    } else {
        let fresh_place := table.used;
        table.used += 1;
        fresh_place
    };
    let link := link_to(place);
    let bucket := client % CLIENT_BUCKETS;
    table.seen[place] = .{
        client,
        seen = now,
        newest,
        older = table.last_seen,
        chain = table.buckets[bucket],
        is_recent = true,
    };
    table.buckets[bucket] = link;
    if table.last_seen != 0 {
        table.seen[u64.(table.last_seen) - 1].newer = link;
    } else {
        table.longest_gone = link;
    }
    table.last_seen = link;
    if table.recent_first == 0 {
        table.recent_first = link;
    }
    table.recent += 1;
    table.count += 1;
};

const NUMBER_CLIENTS: u64 = 0;
const NUMBER_REQUESTS: u64 = 1;
const NUMBER_FRESH: u64 = 2;
const NUMBER_REFUSED: u64 = 3;
const NUMBER_REMEMBERED: u64 = 4;
const NUMBER_UNJUDGED: u64 = 5;

const CLIENTS: live.Kind = .{
    name = "ui clients",
    numbers = .{
        .{ name = "clients" },
        .{ name = "requests" },
        .{ name = "fresh" },
        .{ name = "refused" },
        .{ name = "remembered", bound = .evicts },
        .{ name = "unjudged sessions" },
    },
};

pub const ClientsOptions := struct {
    /// Of the cookie, `__Host-` before it, so no subdomain and no page without TLS can set it.
    cookie: String;
    /// Raised whenever `State` changes its shape: a cookie of another version starts anew instead of being misread.
    version: u32 = 1;
    life: time.Duration = time.hours(24);
    secrets: *seal.Secrets;
};

/// The visitors of one interface. `State` is what the program itself keeps of one, plain numbers with a default. Together
/// with what the cookie keeps of a `Browser` it has to fit `seal.TOKEN_PLAINTEXT_BYTES_MAX`; what is larger goes into a
/// table by an id in here.
///
/// `State` is for what a visitor may set back without harm: a filter, a page of a list, an open panel. Who is signed in
/// and what they may do never belong in it, nor a balance or a count of tries; `std/http/auth` keeps those.
///
/// A seal proves that this program wrote a session and not that it is the latest, and whoever holds an old cookie can
/// send it again. Each session therefore has a serial and the time it was sealed. This table keeps the newest that every
/// visitor has shown, for as long as a cookie lives, and an older one writes nothing: a write is refused with 409, and a
/// request that only reads starts anew.
///
/// The table is this process's memory. After a restart, in a second server that shares the secrets, and for a visitor
/// who had to make room for `CLIENTS_MAX` others, no newest session is known: any unexpired one is taken, and older ones
/// are refused from then on. `ClientsStatistics.unjudged` counts those. A server that keeps no state can promise only
/// that a session is its own and at most `ClientsOptions.life` old. The newest session itself may also be sent more than
/// once: `#http.Once` is what makes a write happen once.
pub const Clients := struct(State: type) {
    options: ClientsOptions;
    table: thread.Mutex(ClientsTable);
    object: live.Object;
} requires State: Plain and meta.size_of(Sealed) + meta.size_of(State) <= seal.TOKEN_PLAINTEXT_BYTES_MAX;

/// What a cookie says of its visitor.
const Held := struct(State: type) {
    browser: Browser = .{};
    /// Drawn at random, only to count visitors by, and shown to nobody.
    client: u64 = 0;
    stamp: Stamp = .{};
    state: State = meta.default(State);
};

/// What the cookie seals before the program's own state: a `Browser` with the newest toast alone, since a whole
/// `ui.Session` is larger than a token. It is `Plain`, so it is written as it lies, R-331.
const Sealed := struct {
    client: u64 = 0;
    stamp: Stamp = .{};
    focus: u64 = 0;
    open: u64 = 0;
    opener: u64 = 0;
    front: u64 = 0;
    calendar: u64 = 0;
    menu_items: u64[MENU_ITEMS_SEALED] = .{};
    scrolls: ScrollSealed[SCROLLS_SEALED] = .{};
    toast: ui.ToastKept = .{};
    calendar_day: s32 = 0;
    coarse: u16 = 0;
    menu_depth: u8 = 0;
    /// A bit for each of `scrolls` that has left the end its list follows.
    ends_left: u8 = 0;
    width: u16 = 0;
    height: u16 = 0;
    /// So that every byte has a name, as `Plain` asks.
    spare: u32 = 0;
};

const MENU_ITEMS_SEALED: u64 = meta.default(ui.Session).menu_items.count;

/// A `ui.ScrollKept` in whole pixels, whether it is a list's or not.
const ScrollSealed := struct {
    panel: u64 = 0;
    across: f32 = 0.0;
    down: s32 = 0;
};

const Sealed.create := fn(browser: *Browser, client: u64, stamp: Stamp) -> Sealed {
    let session := &browser.interface;
    let mut sealed: Sealed = .{
        client,
        stamp,
        focus = session.focus,
        open = session.open,
        opener = session.opener,
        front = session.front,
        calendar = session.calendar,
        menu_items = session.menu_items,
        calendar_day = convert.saturate(s32, session.calendar_day),
        coarse = convert.saturate(u16, browser.coarse),
        menu_depth = convert.saturate(u8, session.menu_depth),
        width = browser.width,
        height = browser.height,
    };
    for index in 0 .. math.min(session.scrolls.count, SCROLLS_SEALED) {
        let kept := &session.scrolls[index];
        let down := convert.round_nearest(f64, kept.scrolled) + f64.(math.round(kept.scroll.y));
        sealed.scrolls[index] = .{ panel = kept.panel, across = kept.scroll.x, down = convert.saturate(s32, down) };
        if kept.has_left_end != 0 {
            sealed.ends_left |= 1 << convert.exact(u8, index);
        }
    }
    for toast in &session.toasts {
        if toast.count > 0 {
            sealed.toast = *toast;
        }
    }
    return sealed;
};

/// `away_seconds` is how long ago it was sealed, by which its toast has aged.
const Sealed.browser := fn(sealed: *Sealed, away_seconds: f32) -> Browser {
    let mut browser: Browser = .{ width = sealed.width, height = sealed.height, coarse = u32.(sealed.coarse) };
    let session := &mut browser.interface;
    session.focus = sealed.focus;
    session.open = sealed.open;
    session.opener = sealed.opener;
    session.front = sealed.front;
    session.calendar = sealed.calendar;
    session.calendar_day = s64.(sealed.calendar_day);
    session.menu_depth = u64.(sealed.menu_depth);
    session.menu_items = sealed.menu_items;
    for index in 0 .. math.min(session.scrolls.count, SCROLLS_SEALED) {
        let kept := &sealed.scrolls[index];
        // For a list this is what was asked for, which its next pass takes over in whole pixels.
        let scroll: f32x2 = .{ kept.across, convert.round_nearest(f32, kept.down) };
        let has_left_end: u64 = if ((sealed.ends_left >> convert.exact(u8, index)) & 1) != 0 { 1 } else { 0 };
        session.scrolls[index] = .{ panel = kept.panel, scroll, has_left_end };
    }
    session.toasts[0] = sealed.toast;
    session.toasts[0].age_seconds += away_seconds;
    return browser;
};

pub const Visit := struct(State: type) {
    browser: Browser;
    state: State;
    client: u64;
    /// Of the session they came with.
    serial: u64;
    /// `.none` for a visitor who came with what the program gave last time.
    fresh: ?Fresh;
};

pub const Clients.create := fn(
    State: type,
    options: ClientsOptions,
    site: meta.Location = meta.caller(),
) -> Result(Clients(State), error.Error)
requires text.starts_with(options.cookie, "__Host-")
{
    let table := thread.Mutex.create(ClientsTable, .{}, .{ name = "ui clients" }, site)!;
    let object := context.live.open(&CLIENTS, options.cookie, site);
    context.live.capacity_set(object, NUMBER_REMEMBERED, CLIENTS_MAX);
    return .value(.{ options, table, object });
};

#resource.Release
pub const Clients.destroy := fn(clients: *mut Clients($State)) {
    context.live.close(clients.object);
    clients.table.destroy();
};

/// Who sent the request, and with it what the interface and the program last knew of them. Refuses a write that a page of
/// another site made the browser send, and one with a session older than the visitor has shown since. A cookie that does
/// not open is no failure: its sender starts anew. One interface serves one request at a time, from here to `close`.
@trace("ui.client.open")
pub const Clients.open := fn(
    clients: *Clients($State),
    exchange: *mut http.Exchange,
) -> Result(Visit(State), error.Error) {
    if not is_same_origin(exchange.request) {
        return clients.refuse(exchange, .cross_site);
    }
    // The input is one for all of them. A handler that failed before its pass left the last visitor's keys in it, and
    // their pointer would light up what it rested on.
    input.tick_end();
    input.frame_end();
    pointer_park();
    let mut held: Held(State) = .{};
    let mut fresh := clients.held_read(exchange, &mut held)!;
    if fresh is .none and clients.is_replayed(held.client, &held.stamp) {
        if not exchange.request.method.is_safe() {
            return clients.refuse(exchange, .session_replayed);
        }
        // Whoever has nothing but an old cookie would otherwise be locked out until it expires.
        held = .{};
        fresh = .some(.cookie_replayed);
    }
    if held.client == 0 {
        secret.entropy_fill(meta.bytes_mut(&mut held.client))!;
    }
    held.browser.hint(exchange.request);
    clients.seen_note(held.client, held.stamp, exchange.now, fresh);
    return .value(
        .{ browser = held.browser, state = held.state, client = held.client, serial = held.stamp.serial, fresh },
    );
};

/// Whether the visitor has shown a newer session. One the table does not hold is taken at its word.
const Clients.is_replayed := fn(clients: *Clients($State), client: u64, stamp: *Stamp) -> b8 {
    let mut newest: ?Stamp = .none;
    clients.table.locked(
        fn[client, mut newest](table) {
            newest = table.newest(client);
            if newest is .none {
                table.statistics.unjudged += 1;
            }
        },
    );
    let .some(known) := newest else {
        context.live.add(clients.object, NUMBER_UNJUDGED, 1);
        return false;
    };
    return stamp.is_before(&known);
};

const Clients.held_read := fn(
    clients: *Clients($State),
    exchange: *mut http.Exchange,
    held: *mut Held(State),
) -> Result(?Fresh, arena.OutOfMemory) {
    let cookie := switch exchange.request.cookie(clients.options.cookie) {
        case .value(.some(value)): { value };
        case .value(.none): { return .value(.some(.no_cookie)); };
        case .error(.repeated): { return .value(.some(.cookie_repeated)); };
        case .error(_): { return .value(.some(.cookie_malformed)); };
    };
    let opened := switch seal.token_open(
        clients.options.secrets,
        clients.label(),
        cookie.reveal(),
        exchange.now,
        exchange.memory,
    ) {
        case .value(bytes): { bytes };
        case .error(.refused): { return .value(.some(.cookie_refused)); };
        case .error(.expired): { return .value(.some(.cookie_expired)); };
        case .error(.out_of_memory): { return .error(.out_of_memory); };
    };
    defer secret.wipe(opened);
    let own := meta.size_of(Sealed);
    if opened.count != own + meta.size_of(State) {
        return .value(.some(.cookie_outdated));
    }
    let mut sealed: Sealed = .{};
    storage.copy(meta.bytes_mut(&mut sealed), opened[..own]);
    storage.copy(meta.bytes_mut(&mut held.state), opened[own..]);
    held.browser = sealed.browser(convert.saturate(f32, (exchange.now - sealed.stamp.sealed).seconds()));
    held.client = sealed.client;
    held.stamp = sealed.stamp;
    return .value(.none);
};

const Clients.label := fn(clients: *Clients($State)) -> String {
    return f"{clients.options.cookie} {clients.options.version}";
};

/// Seals the visit into the answer's cookie. Call it before the answer is sent, after the last pass.
@trace("ui.client.close")
pub const Clients.close := fn(
    clients: *Clients($State),
    exchange: *mut http.Exchange,
    visit: *Visit(State),
) -> Result(void, error.Error) {
    // Past what another tab has shown meanwhile, or this answer would leave the browser with a session that is refused.
    let client := visit.client;
    let mut serial := visit.serial;
    clients.table.locked(
        fn[client, mut serial](table) {
            if let .some(newest) := table.newest(client) {
                serial = math.max(serial, newest.serial);
            }
        },
    );
    let sealed := Sealed.create(&visit.browser, client, .{ serial = serial + 1, sealed = exchange.now });
    let own := meta.size_of(Sealed);
    let mut content: u8[meta.size_of(Sealed) + meta.size_of(State)] = .{};
    storage.copy(content[..own], meta.bytes(&sealed));
    storage.copy(content[own..], meta.bytes(&visit.state));
    let token := seal.token_seal(
        clients.options.secrets,
        clients.label(),
        content[..],
        clients.options.life,
        exchange.now,
        exchange.memory,
    )!;
    exchange.response.cookie_set(
        .{ name = clients.options.cookie, value = http.cookie_value(token)!, age_max = .some(clients.options.life) },
    )!;
};

/// Whether a page of this site sent the request. A browser says so itself, and one too old for that names the origin. A
/// program that is no browser names neither, and carries no cookie anyone else could use.
const is_same_origin := fn(request: *http.Request) -> b8 {
    if request.method.is_safe() {
        return true;
    }
    if let .some(site) := request.header("Sec-Fetch-Site") {
        return site == "same-origin" or site == "none";
    }
    let .some(origin) := request.header("Origin") else {
        return true;
    };
    let .some(host) := request.header("Host") else {
        return false;
    };
    // The origin is compared as it stands, with no text made of the host to compare it with.
    if let .some(rest) := text.strip_prefix(origin, "https://") and rest == host {
        return true;
    }
    if let .some(rest) := text.strip_prefix(origin, "http://") and rest == host {
        return true;
    }
    return false;
};

const Clients.seen_note := fn(clients: *Clients($State), client: u64, stamp: Stamp, now: time.Instant, fresh: ?Fresh) {
    // A cookie that has expired cannot come back, so nothing older has to be remembered.
    let oldest := now - clients.options.life;
    let lately := now - time.seconds(CLIENT_SECONDS);
    let mut present_count: u64 = 0;
    let mut remembered: u64 = 0;
    clients.table.locked(
        fn[client, stamp, now, oldest, lately, fresh, mut present_count, mut remembered](table) {
            let mut newest := stamp;
            if let .some(place) := table.place_of(client) {
                let known := table.seen[place].newest;
                if newest.is_before(&known) {
                    newest = known;
                }
                table.forget(place);
            }
            // They stand in the order they came, so those that are too old are the first.
            while table.longest_gone != 0 limit iterations CLIENTS_MAX {
                let first := u64.(table.longest_gone) - 1;
                if table.seen[first].is_since(oldest) {
                    break;
                }
                table.forget(first);
            }
            table.recent_trim(lately);
            // One without a session of ours may never come back with the one they get, and would push out one who does.
            let is_known := fresh is .none;
            if is_known {
                if table.count == CLIENTS_MAX {
                    table.forget(u64.(table.longest_gone) - 1);
                }
                table.remember(client, now, newest);
            }
            present_count = table.recent + (if is_known { 0 } else { 1 });
            table.statistics.requests += 1;
            if let .some(reason) := fresh {
                table.statistics.fresh[meta.enum_value(reason)] += 1;
            }
            remembered = table.count;
        },
    );
    context.live.set(clients.object, NUMBER_CLIENTS, math.min(present_count, CLIENTS_MAX));
    context.live.set(clients.object, NUMBER_REMEMBERED, remembered);
    context.live.add(clients.object, NUMBER_REQUESTS, 1);
    if let .some(reason) := fresh {
        context.live.add(clients.object, NUMBER_FRESH, 1);
        log.debug("a visitor starts anew", .{ interface = clients.options.cookie, reason });
    }
};

/// Turns the request away and says why, in the answer, in the log and in the numbers.
pub const Clients.refuse := fn(
    clients: *Clients($State),
    exchange: *mut http.Exchange,
    refusal: Refusal,
) -> Result($T, error.Error) {
    let now := exchange.now;
    clients.table.locked(
        fn[refusal, now](table) {
            table.statistics.refused[meta.enum_value(refusal)] += 1;
            table.statistics.last_refusal = .some(refusal);
            table.statistics.last_refused = now;
        },
    );
    context.live.add(clients.object, NUMBER_REFUSED, 1);
    context.live.failed(clients.object, refusal.detail());
    log.warn(
        "an interface refused a request",
        .{ interface = clients.options.cookie, reason = refusal, route = exchange.route, id = exchange.id },
    );
    return exchange.refuse(refusal.status(), refusal.detail());
};

/// What was read or replayed, or the refusal it ended in.
pub const Clients.checked := fn(
    clients: *Clients($State),
    exchange: *mut http.Exchange,
    result: Result($T, Refused),
) -> Result(T, error.Error) {
    return switch result {
        case .value(value): { .value(value) };
        case .error(.refused(refusal)): { clients.refuse(exchange, refusal) };
        case .error(.out_of_memory): { exchange.refuse(.service_unavailable, "there is no memory for this page now") };
    };
};

pub const Clients.statistics := fn(clients: *Clients($State)) -> ClientsStatistics {
    let now := context.clock.now();
    let mut statistics: ClientsStatistics = .{};
    clients.table.locked(
        fn[now, mut statistics](table) {
            statistics = table.statistics;
            // The line runs from the one longest gone, so those that came lately are the last.
            let mut link := table.longest_gone;
            while link != 0 limit iterations CLIENTS_MAX {
                let seen := &table.seen[u64.(link) - 1];
                if seen.is_since(now - time.seconds(CLIENT_SECONDS)) {
                    statistics.clients += 1;
                }
                link = seen.newer;
            }
        },
    );
    return statistics;
};

// The page around the elements.

/// How a link to the page looks where somebody posts it. An address that is not `http` or `https` is left out, so none
/// can carry a script.
pub const Metadata := struct {
    title: String = "";
    description: String = "";
    canonical_url: String = "";
    kind: String = "website";
    site_name: String = "";
    author_name: String = "";
    /// `en_US`.
    locale: String = "";
    image_url: String = "";
    image_description: String = "";
    card: enum u8 { none; summary; summary_large_image; } = .none;
    /// Where the page answers with `Metadata.oembed` as JSON.
    oembed_url: String = "";
};

const url_kept := fn(address: String) -> ?url.Url {
    let .value(parsed) := url.parse(address) else {
        return .none;
    };
    return switch parsed.parts().scheme {
        case .http, .https: { .some(parsed) };
        case .ws, .wss: { .none };
    };
};

/// The address as a person wrote it, "" for one that is left out.
const url_text := fn(address: String) -> String {
    return if url_kept(address) is .some(_) { address } else { "" };
};

const named_tag := fn(name: String, value: String) -> html.Safe {
    return if value.count == 0 {
        html""
    } else {
        html"<meta name=\"{name}\" content=\"{value}\">
"
    };
};

const property_tag := fn(name: String, value: String) -> html.Safe {
    return if value.count == 0 {
        html""
    } else {
        html"<meta property=\"{name}\" content=\"{value}\">
"
    };
};

/// The tags for the head of a page: OpenGraph, a card, and the link to the page's oEmbed. An empty field writes none.
pub const Metadata.tags := fn(metadata: *Metadata) -> html.Safe {
    let address := url_text(metadata.canonical_url);
    let image := url_text(metadata.image_url);
    let image_description := if image.count > 0 { metadata.image_description } else { "" };
    let summary := named_tag("description", metadata.description);
    let graph := html.each(
        &.{
            property_tag("og:title", metadata.title),
            property_tag("og:description", metadata.description),
            property_tag("og:type", metadata.kind),
            property_tag("og:url", address),
            property_tag("og:image", image),
            property_tag("og:image:alt", image_description),
            property_tag("og:site_name", metadata.site_name),
            property_tag("og:locale", metadata.locale),
        },
        fn(element) *element,
    );

    let card_name := switch metadata.card {
        case .none: { "" };
        case .summary: { "summary" };
        case .summary_large_image: { "summary_large_image" };
    };
    let card := if card_name.count > 0 {
        html.each(
            &.{
                named_tag("twitter:card", card_name),
                named_tag("twitter:title", metadata.title),
                named_tag("twitter:description", metadata.description),
                named_tag("twitter:image", image),
            },
            fn(element) *element,
        )
    } else {
        html""
    };

    let .some(oembed_address) := url_kept(metadata.oembed_url) else {
        return html"{summary}{graph}{card}";
    };
    let title := if metadata.title.count > 0 { attributes" title=\"{metadata.title}\"" } else { attributes"" };
    return html"{summary}{graph}{card}<link rel=\"alternate\" type=\"application/json+oembed\" href=\"{oembed_address}\"{title}>
";
};

/// oEmbed 1.0, for `exchange.response.json`. `type` is `link`: a page of an interface has no player to describe.
pub const Oembed := struct {
    version: String = "1.0";
    type: String = "link";
    title: ?String = .none;
    provider_name: ?String = .none;
    author_name: ?String = .none;
    thumbnail_url: ?String = .none;
};

pub const Metadata.oembed := fn(metadata: *Metadata) -> Oembed {
    return .{
        title = oembed_field(metadata.title),
        provider_name = oembed_field(metadata.site_name),
        author_name = oembed_field(metadata.author_name),
        thumbnail_url = oembed_field(url_text(metadata.image_url)),
    };
};

const oembed_field := fn(value: String) -> ?String {
    return if value.count == 0 { .none } else { .some(text.truncate(value, METADATA_FIELD_BYTES_MAX)) };
};

/// What a page is sent with beside its elements.
pub const Head := struct {
    title: String;
    /// Of the page's words, for a screen reader's voice.
    language: String = "en";
    metadata: ?*Metadata = .none;
    fonts: Slice(*style_sheet.Font) = .{};
    /// The page brings its script. Without it every press is a post and a new page.
    is_live: b8 = false;
    /// The page's form carries a key, and each upload's another, for routes under `#http.Once`.
    is_once: b8 = false;
    notices: Notices = .{};
};

/// What a live page says when something came to nothing. Without a script the browser says it.
pub const Notices := struct {
    refused: String = "The server did not take what you did last. Load the page again if it does not go on.";
    unreachable: String = "The server cannot be reached. What you did last was not saved.";
    uncopied: String = "The browser did not let the page copy it.";
};

/// Text nobody can guess, for a nonce or a form's key.
pub const token_random := fn(
    memory: *mut arena.Arena,
) -> Result(String, union { entropy_unavailable; out_of_memory; }) {
    let mut bytes: u8[TOKEN_BYTES] = .{};
    secret.entropy_fill(bytes[..])!;
    // Two digits for each byte, written where they stand and not as a text of their own for each byte.
    let digits := memory.push_uninitialized(u8, TOKEN_BYTES * 2)!;
    for index in 0 .. TOKEN_BYTES {
        digits[index * 2] = HEX_DIGITS.bytes()[u64.(bytes[index] >> 4)];
        digits[index * 2 + 1] = HEX_DIGITS.bytes()[u64.(bytes[index] & 15)];
    }
    return .value(text.from_utf8(digits).or(""));
};

/// What a page may do: nothing but its own styles, fonts and forms, and with a nonce the one script that bears it.
pub const policy := fn(nonce: ?String) -> String {
    let scripts := if let .some(given) := nonce { f"script-src 'nonce-{given}'; connect-src 'self'; " } else { "" };
    return f"default-src 'none'; img-src data:; style-src 'unsafe-inline'; font-src 'self'; {scripts}frame-ancestors 'none'; base-uri 'none'; form-action 'self'";
};

/// What a presenter puts into the frame both share.
pub const Frame := struct {
    /// Everything between `<style>` and `</style>`.
    style: html.Css;
    /// The page's own form, whole. The uploads' stand behind it.
    form_open: html.Safe;
    body: html.Safe;
    form_close: html.Safe;
    /// What an event of the page copied, `Board.copied_take`.
    copied: html.Safe = html"";
    script: html.Script;
};

/// Sends a page of either presenter: the frame, the nonce, the key and the policy.
pub const page_send := fn(
    exchange: *mut http.Exchange,
    form: *Form,
    head: *Head,
    frame: *Frame,
) -> Result(http.Status, error.Error) {
    let nonce: ?String = if head.is_live { .some(token_random(exchange.memory)!) } else { .none };
    let key: ?String = if head.is_once { .some(token_random(exchange.memory)!) } else { .none };
    exchange.response.header_set("Content-Security-Policy", policy(nonce))!;
    // The key and what a person typed are of this answer alone.
    exchange.response.header_set("Cache-Control", "no-store")!;

    let title := text.truncate(head.title, TITLE_BYTES_MAX);
    let tags := if let .some(metadata) := head.metadata { metadata.tags() } else { html"" };
    let uploads := form.upload_forms(exchange.memory, head.is_once)!;
    let live_part := if let .some(given) := nonce {
        html"<p id=\"nya-notice\" role=\"alert\" data-refused=\"{head.notices.refused}\" data-unreachable=\"{head.notices.unreachable}\" data-uncopied=\"{head.notices.uncopied}\"></p>
<p id=\"nya-said\" role=\"status\"></p>
<script nonce=\"{given}\">
{frame.script}</script>
"
    } else {
        html""
    };
    exchange.response.html(
        html"<!doctype html>
<html lang=\"{head.language}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">
<title>{title}</title>
{tags}<link rel=\"icon\" href=\"data:,\">
<style>
{frame.style}</style></head><body>
{frame.form_open}{head_fields(key)}{frame.body}{frame.form_close}{uploads}{frame.copied}{live_part}</body></html>
",
    )!;
    return .value(.ok);
};

// The presenter.

const NUMBER_WIDGETS: u64 = 0;
const NUMBER_BYTES: u64 = 1;
const NUMBER_DROPPED: u64 = 2;
const NUMBER_PASSES: u64 = 3;

/// What `context.live` lists of either presenter.
pub const PRESENTED: live.Kind = .{
    name = "ui page",
    numbers = .{
        .{ name = "widgets" },
        .{ name = "bytes", unit = .bytes },
        .{ name = "dropped widgets" },
        .{ name = "passes" },
    },
};

/// Lists what the last pass left, before a page is sent.
pub const presented_note := fn(object: live.Object, form: *Form, markup: *style_sheet.Markup) {
    context.live.set(object, NUMBER_WIDGETS, form.drawn);
    context.live.set(object, NUMBER_BYTES, markup.bytes);
    context.live.set(object, NUMBER_DROPPED, markup.dropped);
    context.live.add(object, NUMBER_PASSES, 1);
    if form.drawn > form.count {
        log.warn("a page has widgets that take no input", .{ widgets = form.drawn, widgets_max = WIDGETS_MAX });
    }
    if form.uploads_dropped > 0 {
        log.warn(
            "a page has uploads that take no file",
            .{ dropped = form.uploads_dropped, uploads_max = UPLOADS_MAX },
        );
    }
};

pub const Statistics := struct {
    widgets: u64;
    bytes: u64;
    /// Widgets that did not fit the page.
    dropped: u64;
    /// Widgets on the page that nothing can be posted for.
    unreachable: u64;
};

pub const statistics_of := fn(form: *Form, markup: *style_sheet.Markup) -> Statistics {
    return .{
        widgets = form.drawn,
        bytes = markup.bytes,
        dropped = markup.dropped,
        unreachable = form.drawn - form.count,
    };
};

pub const Options := struct {
    /// What a character of the layout takes. The browser lays the page out with its own font and never shows it.
    cell: f32x2 = .{ 8.0, 18.0 };
    memory: *mut arena.Arena = context.allocator;
};

pub const Document := struct {
    options: Options;
    form: Form;
    board: Board;
    markup: style_sheet.Markup;
    looks: Slice(*mut present.Look);
    depth: u64 = 0;
    has_look: b8 = false;
    /// How deep each `<section>` that is still open stands.
    sections: u32[DEPTH_MAX] = .{};
    section_count: u64 = 0;
    object: live.Object;
};

pub const PRESENTER: present.Presenter(Document) = .{
    name = "document",
    look_build,
    look_use,
    measure,
    advance,
    fit,
    draw,
};

pub const Document.create := fn(
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Document, arena.OutOfMemory)
requires options.cell.x > 0.0 and options.cell.y > 0.0
{
    let form := Form.create(options.memory, site)!;
    let looks := options.memory.push_uninitialized(present.Look, present.LOOKS_MAX, site)!;
    let board := Board.create(options.memory);
    // The markup holds an arena of its own, so it is the last call that can fail. Each widget closes at most as many
    // sections as are open, and together no more than were opened.
    let markup := style_sheet.Markup.create(options.memory, WIDGETS_MAX * 4, BODY_BYTES_MAX, site)!;
    return .value(.{ options, form, board, markup, looks, object = context.live.open(&PRESENTED, "document", site) });
};

#resource.Release
pub const Document.destroy := fn(document: *mut Document) {
    document.markup.destroy();
    context.live.close(document.object);
};

/// Forgets the last pass. Call it before each draw pass, and never between a post and its replay.
pub const Document.reset := fn(document: *mut Document) {
    document.form.reset();
    document.markup.reset();
    document.board.pasted = "";
    document.section_count = 0;
};

pub const Document.statistics := fn(document: *Document) -> Statistics {
    return statistics_of(&document.form, &document.markup);
};

/// The elements of the last pass, every section closed. What a dialog or an open list lies over is `inert`, so that the
/// browser offers it to nobody: the pass would turn the press away.
pub const Document.body := fn(document: *mut Document) -> html.Safe {
    let form := &document.form;
    // Rows that cover are few and a page has no more than one dialog's worth of layers, so they are told apart first and
    // a row is compared with them alone. Without the room for that list the rows are compared with all rows.
    let coverers := form.coverers(context.temporary);
    for row in form.rows[..form.count] {
        if row.control == .none or row.is_inert {
            continue;
        }
        let is_covered := if let .value(found) := &coverers { found.is_over(row) } else { form.is_covered(row) };
        if not is_covered {
            continue;
        }
        row.is_inert = true;
        let element := document.markup.parts[row.part];
        document.markup.parts[row.part] = html"<div class=\"nya-covered\" inert>{element}</div>
";
    }
    let closing := html.each(document.sections[..document.section_count], fn(_) SECTION_CLOSE);
    return document.markup.body_closed(html"{document.form.row_rest()}{closing}");
};

/// For the `Input` of the program's passes.
pub const Document.clipboard := fn(document: *mut Document) -> Clipboard {
    return document.board.clipboard();
};

/// Answers with the page, for a `GET` and for a live event alike: the script takes the form out of it.
@trace("ui.document.send")
pub const Document.send := fn(
    document: *mut Document,
    exchange: *mut http.Exchange,
    head: Head,
) -> Result(http.Status, error.Error) {
    presented_note(document.object, &document.form, &document.markup);
    let plain: ui.Style = .{};
    let look := if document.has_look { document.looks[0] } else { present.look_scale(&plain, 1.0) };
    // A page that is opened copies nothing, whatever a post before it did.
    let copied := document.board.copied_take();
    let is_answer := exchange.request.method == .post;
    return page_send(
        exchange,
        &document.form,
        &head,
        &Frame.{
            style = css"{style_sheet.tokens(&look)}{style_sheet.font_faces(head.fonts)}{STYLE}",
            form_open = html"<main><form id=\"nya-surface\" method=\"post\">
",
            body = document.body(),
            form_close = html"</form></main>
",
            copied = if is_answer { copied } else { html"" },
            script = SCRIPT,
        },
    );
};

/// Replays one event of the live script. The caller then runs its passes and answers with `send`.
@trace("ui.document.event")
pub const Document.event := fn(
    document: *mut Document,
    $passes: Passes($Program),
    application: *mut Program,
    posted: *Event,
) -> Result(Outcome, Refused) {
    document.board.begin("");
    return document.form.event(passes, application, posted);
};

const look_build := fn(document: *mut Document, depth: u64, style: *ui.Style, scale: f32) -> present.Look {
    assert depth < document.looks.count;
    let mut look := present.look_scale(style, scale);
    for role in 0 .. look.line_heights.count {
        look.line_heights[role] = document.options.cell.y;
    }
    document.looks[depth] = look;
    if depth == 0 {
        document.has_look = true;
    }
    return look;
};

const look_use := fn(document: *mut Document, depth: u64) {
    assert depth < document.looks.count;
    document.depth = depth;
};

const measure := fn(
    document: *mut Document,
    _: ui.TextRole,
    content: String,
    room: f32,
    overflow: ui.Overflow,
) -> f32x2 {
    return cells_measure(document.options.cell, content, room, overflow);
};

const advance := fn(document: *mut Document, _: ui.TextRole, content: String, bytes: u64) -> f32 {
    return cells_width(document.options.cell, text.truncate(content, bytes));
};

const fit := fn(document: *mut Document, _: ui.TextRole, content: String, room: f32) -> u64 {
    return cells_fit(document.options.cell, content, room);
};

pub const cells_width := fn(cell: f32x2, content: String) -> f32 {
    return convert.round_nearest(f32, terminal.text_width(content)) * cell.x;
};

/// The bytes of the leading characters that `room` holds.
pub const cells_fit := fn(cell: f32x2, content: String, room: f32) -> u64 {
    let columns := math.floor(room / cell.x);
    let mut width: f32 = 0.0;
    let mut bytes: u64 = 0;
    for character in content {
        width += convert.round_nearest(f32, terminal.character_width(character));
        if width > columns {
            break;
        }
        bytes += text.encode(character).count;
    }
    return bytes;
};

/// The size of `content` where it breaks at words, a word longer than a line where the line ends, as a browser breaks it
/// with `overflow-wrap: anywhere`. Its letters are a little narrower than a cell, so it never needs a line more.
pub const cells_measure := fn(cell: f32x2, content: String, room: f32, overflow: ui.Overflow) -> f32x2 {
    let width := cells_width(cell, content);
    if overflow != .wrap or room <= 0.0 or width <= room {
        return .{ width, cell.y };
    }
    let columns := convert.saturate(u64, math.max(math.floor(room / cell.x), 1.0));
    let mut lines: u64 = 1;
    let mut used: u64 = 0;
    let mut rest := content;
    while rest.count > 0 limit iterations content.count + 1 {
        let end := text.find(rest, " ").or(rest.count);
        let word := terminal.text_width(rest[..end]);
        rest = rest[math.min(end + 1, rest.count)..];
        if word == 0 {
            continue;
        }
        if used > 0 and used + 1 + word <= columns {
            used += 1 + word;
            continue;
        }
        if used > 0 {
            lines += 1;
        }
        lines += (word - 1) / columns;
        used = word - (word - 1) / columns * columns;
    }
    return .{ convert.round_nearest(f32, columns) * cell.x, convert.round_nearest(f32, lines) * cell.y };
};

const control_of := fn(widget: *present.WidgetDraw) -> Control {
    if widget.state.is_disabled {
        return .none;
    }
    return switch widget.kind() {
        case .button, .chrome, .selectable, .segment, .row, .menu_item, .section, .dropdown: { .submit };
        case .toggle: { .check };
        case .radio: { .radio };
        case .slider: { .range };
        case .field: { .text };
        case .color_picker: { .color };
        case .scrim, .page, .panel, .label, .chart, .icon, .qr, .grip, .scrollbar, .rule, .stripe, .underline, .upload,
            .radial, .header, .meter, .heat, .pair, .tag: { .none };
    };
};

/// The browser greys a disabled control and takes it out of the tab order by itself. The two others are for the sheet.
const state_attributes := fn(state: *present.WidgetState) -> html.Attributes {
    let disabled := if state.is_disabled { attributes" disabled" } else { attributes"" };
    let focused := if state.is_focused { attributes" data-focused=\"1\"" } else { attributes"" };
    let held := if state.is_held { attributes" data-held=\"1\"" } else { attributes"" };
    return html.each(&.{ disabled, focused, held }, fn(part) *part);
};

const draw := fn(document: *mut Document, widget: *present.WidgetDraw) {
    document.markup.write_some(document.form.row_words(widget));
    document.sections_close(widget);
    let reach := if widget.is_unclipped { widget.bounds } else { widget.bounds.intersection(widget.clip) };
    let name := document.form.add(widget, control_of(widget), reach);
    let row := document.form.row_begin(&name, widget);
    let element := switch document.element(&name, widget, row) {
        case .value(made): { made };
        case .error(.out_of_memory): {
            document.markup.drop();
            return;
        };
    };
    let part := document.markup.count;
    if not document.markup.write(element) {
        return;
    }
    if document.form.count == document.form.drawn {
        document.form.rows[document.form.count - 1].part = part;
    }
    if widget.content is .panel(_) {
        document.sections[document.section_count] = widget.nesting;
        document.section_count += 1;
    }
};

/// Closes the sections this widget no longer stands in. A panel counts itself.
const Document.sections_close := fn(document: *mut Document, widget: *present.WidgetDraw) {
    let inside := if widget.content is .panel(_) { math.max(widget.nesting, 1) - 1 } else { widget.nesting };
    while document.section_count > 0 and document.sections[document.section_count - 1] > inside
        limit iterations document.sections.count {
            // One that does not fit stays open, and `body` closes it after what did.
            if not document.markup.write(SECTION_CLOSE) {
                return;
            }
            document.section_count -= 1;
        }
};

const SECTION_CLOSE: html.Safe = html"</section>
";

const Document.element := fn(
    document: *Document,
    name: *Name,
    widget: *present.WidgetDraw,
    row: html.Attributes,
) -> Result(html.Safe, arena.OutOfMemory) {
    let label := widget.label;
    let state := state_attributes(&widget.state);
    let kind := style_sheet.kind_name(widget.kind());
    let id := name.id;
    let button := attributes" id=\"{id}\"{name.press_attributes()} class=\"nya-{kind}\"";
    return .value(
        switch &widget.content {
            case .button, .chrome(_): { html"<button{button}{state}>{label}</button>
" };
            case .selectable(choice), .segment(choice), .row(choice): {
                html"<button{button}{row} aria-pressed=\"{choice.is_on}\"{state}>{label}</button>
"
            };
            case .section(mark): {
                html"<button{button} aria-expanded=\"{mark.mark == .expanded}\"{state}>{label}</button>
"
            };
            case .menu_item(item): {
                let hint := if item.hint.count > 0 { html" <kbd>{item.hint}</kbd>" } else { html"" };
                html"<button{button}{menu_role(item)}{state}>{label}{hint}</button>
"
            };
            case .toggle(choice): {
                let checked := if choice.is_on { attributes" checked" } else { attributes"" };
                html"<label id=\"{id}\" class=\"nya-toggle\" data-seen=\"{name.seen}\">{name.drawn_field()}<input id=\"{id}-i\" name=\"{id}\" type=\"checkbox\"{checked}{state}> {label}</label>
"
            };
            case .radio(choice): {
                // One name for all, so the browser lets go of one when it takes another. The program decides in any case.
                let checked := if choice.is_on { attributes" checked" } else { attributes"" };
                html"<label id=\"{id}\" class=\"nya-radio\" data-seen=\"{name.seen}\">{name.drawn_field()}<input id=\"{id}-i\" type=\"radio\" name=\"{RADIO_FIELD}\" value=\"{id}\"{checked}{state}> {label}</label>
"
            };
            case .slider(slider): {
                html"<div id=\"{id}\" class=\"nya-slider\">{name.drawn_field()}<label for=\"{id}-i\">{label}</label> <input id=\"{id}-i\" name=\"{id}\" type=\"range\" min=\"0\" max=\"{RANGE_MAX}\" value=\"{range_place(slider.share)}\" aria-label=\"{label}\"{state}></div>
"
            };
            case .field(field): {
                let kind_of_text := if field.is_masked { "password" } else { "text" };
                html"<div id=\"{id}\" class=\"nya-field\" data-seen=\"{name.seen}\">{name.drawn_field()}<label for=\"{id}-i\">{label}</label> <input id=\"{id}-i\" name=\"{id}\" type=\"{kind_of_text}\" maxlength=\"{field.bytes_max}\" value=\"{field_text(field)}\" placeholder=\"{field.placeholder}\"{filled_attribute(field)} aria-label=\"{field_name(label, field)}\"{state}></div>
"
            };
            case .dropdown(dropdown): {
                // Its open list arrives as selectables of their own.
                html"<div id=\"{id}\" class=\"nya-dropdown\"><label for=\"{id}-i\">{label}</label> <button id=\"{id}-i\"{name.press_attributes()} aria-haspopup=\"listbox\" aria-expanded=\"{dropdown.is_open}\"{state}>{dropdown.chosen}</button></div>
"
            };
            case .color_picker(picker): {
                let code := picker.value.to_u32() >> 8;
                let written := f"#{code:0>6x}";
                html"<div id=\"{id}\" class=\"nya-picker\">{name.drawn_field()}<label for=\"{id}-i\">{label}</label> <input id=\"{id}-i\" name=\"{id}\" type=\"color\" value=\"{written}\" aria-label=\"{label}\"{state}></div>
"
            };
            case .panel(panel): { section_open(id, label, panel.options) };
            case .qr(code): {
                let width := f"{style_sheet.pixels(widget.bounds.width)}";
                let height := f"{style_sheet.pixels(widget.bounds.height)}";
                let image := style_sheet.qr_image(code, width, height)!;
                let words := html"{label}";
                html"<div id=\"{id}\" class=\"nya-qr\" role=\"img\" aria-label=\"{label}\">{image.or(words)}</div>
"
            };
            case .header(_): { html"<h3 id=\"{id}\" class=\"nya-header\">{label}</h3>
" };
            case .meter(meter): {
                html"<label id=\"{id}\" class=\"nya-meter\">{label} <meter min=\"0\" max=\"{meter.cells}\" value=\"{meter.filled}\">{meter.value}</meter> {meter.value}</label>
"
            };
            case .heat(_): {
                html"<div id=\"{id}\" class=\"nya-heat\" role=\"img\" aria-label=\"{label}\">{label}</div>
"
            };
            case .tag(_): { html"<span id=\"{id}\" class=\"nya-tag\">{label}</span>
" };
            case .pair(pair): {
                let unit := if pair.unit.count > 0 { html" {pair.unit}" } else { html"" };
                html"<dl id=\"{id}\" class=\"nya-pair\"><dt>{label}</dt><dd>{pair.value}{unit}</dd></dl>
"
            };
            case .label(_): { html"<p id=\"{id}\" class=\"nya-label\"{name.said_attribute()}>{label}</p>
" };
            case .upload(upload): {
                html"<div id=\"{id}\" class=\"nya-upload\">{document.form.upload_controls(name, widget, upload, true)}</div>
"
            };
            case .radial(radial): {
                let items := radial_items(radial, attributes"");
                html"<ol id=\"{id}\" class=\"nya-radial\" role=\"listbox\">{items}</ol>
"
            };
            case .chart(_): {
                // Not drawn, and said to be there, since a reader has no other way to know that something is missing.
                html"<div id=\"{id}\" class=\"nya-chart\" role=\"img\" aria-label=\"{label}\"></div>
"
            };
            case .scrim, .page, .icon(_), .grip(_), .scrollbar(_), .rule, .stripe, .underline(_): {
                html"<div id=\"{id}\" class=\"nya-{kind}\" aria-hidden=\"true\">{label}</div>
"
            };
        },
    );
};

pub const menu_role := fn(item: *present.MenuItemDraw) -> html.Attributes {
    return if item.is_checked {
        attributes" role=\"menuitemcheckbox\" aria-checked=\"true\""
    } else if item.is_submenu {
        attributes" role=\"menuitem\" aria-haspopup=\"menu\""
    } else {
        attributes" role=\"menuitem\""
    };
};

/// The choices of a wheel as a list in its order, which is what a reader hears of a ring of words.
pub const radial_items := fn(radial: *present.RadialDraw, lit_attributes: html.Attributes) -> html.Safe {
    // The lit choice stands between the others, which are each written once with no index to ask for.
    let count := radial.items.count;
    let lit := math.min(radial.lit.or(count), count);
    let before := html.each(
        radial.items[0 .. lit],
        fn(item) html"<li role=\"option\" aria-selected=\"false\">{*item}</li>",
    );
    let is_lit := lit < count;
    let middle := if is_lit {
        html"<li role=\"option\" aria-selected=\"true\"{lit_attributes}>{radial.items[lit]}</li>"
    } else {
        html""
    };
    let after := html.each(
        radial.items[math.min(lit + 1, count) .. count],
        fn(item) html"<li role=\"option\" aria-selected=\"false\">{*item}</li>",
    );
    return html"{before}{middle}{after}";
};

/// A panel, left open: what stands in it follows.
const section_open := fn(id: String, label: String, options: *ui.Panel) -> html.Safe {
    let is_grid := options.direction == .grid;
    let flow := switch options.direction {
        case .row, .flow: { " nya-row" };
        case .grid: { " nya-grid" };
        case .column: { "" };
    };
    let frame := if options.is_frameless { " nya-frameless" } else { "" };
    let group := if label.count > 0 { attributes" role=\"group\" aria-label=\"{label}\"" } else { attributes"" };
    let heading := if label.count > 0 { html"<h2>{label}</h2>" } else { html"" };

    let is_capped := options.width.kind == .fixed and options.width.value > 0.0;
    // The most it takes: a narrower window gets a narrower column.
    let width := if is_capped { css"max-width:{style_sheet.pixels(options.width.value)}px" } else { css"" };
    let columns := if not is_grid {
        css""
    } else if options.columns > 0 {
        css"grid-template-columns:repeat({options.columns},minmax(0,1fr))"
    } else {
        let least := style_sheet.pixels(math.max(options.column_minimum, 1.0));
        css"grid-template-columns:repeat(auto-fill,minmax({least}px,1fr))"
    };
    let between := if is_capped and is_grid { css";" } else { css"" };
    let rules := if is_capped or is_grid { attributes" style=\"{width}{between}{columns}\"" } else { attributes"" };
    return html"<section id=\"{id}\" class=\"nya-panel{flow}{frame}\"{group}{rules}>{heading}
";
};

const STYLE: html.Css = css"  *,*::before,*::after{{box-sizing:border-box}
  html,body{{margin:0;min-height:100%;background:var(--nya-bg);color:var(--nya-text);font:14px/1.6 'IBM Plex Mono',ui-monospace,'SF Mono','JetBrains Mono',Menlo,Consolas,monospace;-webkit-font-smoothing:antialiased}
  main{{max-width:720px;margin:0 auto;padding:40px 16px}
  #nya-surface{{display:flex;flex-direction:column;align-items:center;gap:16px}
  .nya-panel{{display:flex;flex-direction:column;gap:10px;width:100%;min-width:0}.nya-covered{{display:contents}
  .nya-grid{{display:grid;gap:6px;align-items:center}.nya-grid>button,.nya-grid>.nya-covered>button{{align-self:stretch;min-width:0;padding:6px 0}
  #nya-surface>.nya-panel{{max-width:560px}
  #nya-surface>.nya-panel:not(.nya-frameless){{background:var(--nya-panel);border:1px solid var(--nya-line);border-radius:var(--nya-radius);padding:4px 28px 24px;box-shadow:0 12px 32px -12px rgba(0,0,0,.35)}
  .nya-panel>h2,h3.nya-header{{margin:16px 0 2px;padding-bottom:6px;font-size:15px;font-weight:400;text-transform:uppercase;letter-spacing:var(--nya-tracking);color:var(--nya-text-strong);border-bottom:var(--nya-rule) solid var(--nya-line)}
  .nya-panel>h2::before,h3.nya-header::before{{content:'> ';color:var(--nya-dim)}h3.nya-header{{font-size:13px;margin:8px 0 0}
  label.nya-meter{{display:grid;grid-template-columns:1fr auto;gap:4px 12px;font-size:12px;font-weight:400;letter-spacing:var(--nya-tracking);text-transform:uppercase}
  label.nya-meter meter{{grid-column:1/-1;grid-row:2;width:100%;height:10px;-webkit-appearance:none;appearance:none;background:none}
  meter::-webkit-meter-bar{{background:repeating-linear-gradient(90deg,var(--nya-line) 0 12px,transparent 12px 15px);border:0;border-radius:0;height:10px}
  meter::-webkit-meter-optimum-value,meter::-webkit-meter-suboptimum-value,meter::-webkit-meter-even-less-good-value{{background:repeating-linear-gradient(90deg,var(--nya-accent) 0 12px,transparent 12px 15px)}
  meter::-moz-meter-bar{{background:repeating-linear-gradient(90deg,var(--nya-accent) 0 12px,transparent 12px 15px)}
  dl.nya-pair{{margin:0}dl.nya-pair dt{{font-size:12px;letter-spacing:var(--nya-tracking);text-transform:uppercase;color:var(--nya-dim)}dl.nya-pair dd{{margin:0;color:var(--nya-text-strong)}
  .nya-heat{{font-size:12px;letter-spacing:var(--nya-tracking);text-transform:uppercase;color:var(--nya-dim)}.nya-heat::before{{content:'> '}
  button.nya-segment{{background:var(--nya-btn);color:var(--nya-text);border:0;border-radius:var(--nya-radius);padding:9px 16px;min-height:40px;cursor:pointer;font:inherit;flex:1}button.nya-segment:hover{{background:var(--nya-btn-hover)}
  button.nya-segment[aria-pressed=\"true\"]{{box-shadow:inset var(--nya-focus) 0 0 var(--nya-accent),inset 0 0 0 1px var(--nya-accent);color:var(--nya-text-strong)}
  .nya-row{{flex-direction:row;flex-wrap:wrap;align-items:center;gap:8px 12px}.nya-row:has(.nya-field){{align-items:flex-end}
  .nya-row>.nya-label,.nya-row>.nya-field{{flex:1 1 6em}.nya-row>.nya-frameless{{width:auto;flex:1 1 6em;align-items:center}
  p{{margin:0;overflow-wrap:anywhere}.nya-label{{color:var(--nya-dim);font-size:14px}.nya-row>.nya-label{{color:var(--nya-text)}
  label{{font-size:13px;font-weight:600}
  .nya-field,.nya-dropdown{{display:grid;gap:6px}
  .nya-slider,.nya-picker{{display:flex;gap:12px;align-items:center;justify-content:space-between}
  input[type=text],input[type=password]{{width:100%;background:var(--nya-track);color:var(--nya-text);border:1px solid var(--nya-line);border-radius:var(--nya-radius);padding:9px 12px;min-height:40px;font:inherit}
  input[type=text]:focus,input[type=password]:focus{{outline:none;border-color:var(--nya-accent);box-shadow:0 0 0 3px color-mix(in srgb,var(--nya-accent) 30%,transparent)}
  input::placeholder{{color:var(--nya-dim);opacity:1}
  input[type=range]{{flex:1;max-width:60%}
  input[type=range],input[type=checkbox],input[type=radio]{{accent-color:var(--nya-accent)}
  input[type=checkbox],input[type=radio]{{width:16px;height:16px;margin:0}
  input[type=color]{{width:44px;height:32px;padding:2px;background:var(--nya-track);border:1px solid var(--nya-line);border-radius:var(--nya-radius);cursor:pointer}
  .nya-upload{{display:flex;gap:12px;align-items:center;flex-wrap:wrap}.nya-qr svg{{max-width:100%;height:auto}
  button.nya-button,button.nya-selectable,.nya-dropdown button,.nya-upload button{{background:var(--nya-btn);color:var(--nya-text-strong);border:1px solid var(--nya-line);border-radius:var(--nya-radius);padding:9px 16px;min-height:40px;cursor:pointer;font:inherit;font-size:14px;font-weight:600;align-self:flex-start}.nya-row>button{{align-self:auto}
  button.nya-selectable{{background:transparent}
  button.nya-button:hover,button.nya-selectable:hover,.nya-dropdown button:hover,.nya-upload button:hover{{background:var(--nya-btn-hover)}button.nya-button:active{{background:var(--nya-btn-press)}
  button.nya-row{{display:block;width:100%;min-height:4px;background:transparent;border:0;cursor:pointer}
  button.nya-row:hover{{background:color-mix(in srgb,var(--nya-text) var(--nya-row-hover),transparent)}
  button.nya-row[aria-pressed=\"true\"]{{background:color-mix(in srgb,var(--nya-accent) var(--nya-chosen),transparent)}
  button[aria-pressed=\"true\"]{{background:color-mix(in srgb,var(--nya-accent) var(--nya-chosen),var(--nya-btn));color:var(--nya-text-strong)}
  .nya-toggle,.nya-radio{{display:flex;gap:10px;align-items:center;cursor:pointer;font-size:15px;font-weight:400}
  .nya-enter{{position:absolute;left:-10000px;width:1px;height:1px;overflow:hidden;opacity:0}
  :focus-visible{{outline:2px solid var(--nya-accent);outline-offset:2px}
  [data-focused=\"1\"]{{box-shadow:inset var(--nya-focus) 0 0 var(--nya-accent)}
  #nya-notice{{position:fixed;left:0;right:0;bottom:0;margin:0;padding:var(--nya-inset);text-align:center;z-index:2147483647;background:var(--nya-panel);color:var(--nya-text-strong);box-shadow:0 0 0 1px var(--nya-line)}#nya-notice:empty{{display:none}
  #nya-said{{position:fixed;width:1px;height:1px;margin:0;overflow:hidden;clip-path:inset(50%);white-space:nowrap}
";

// One request at a time and the rest in order. Each names its widget by the id the program knows it by, so what is typed
// while an answer is on its way goes back into the same field or nowhere, and never into the one that now stands there.
// An answer waits for a button that is held and for a letter that is being composed, since it puts new elements in
// their place. A password that was typed stays while the program still holds one. An upload's form stands beside the
// surface, so its button is the browser's own.
const SCRIPT: html.Script = script"(function(){{
  var surface=document.getElementById('nya-surface'),notice=document.getElementById('nya-notice');
  var queue=[],busy=false,pressing=false,composing=false,due=null;
  function host(t){{var h=t.closest('[id]');return h?document.getElementById(h.id.replace(/-i$/,'')):null;}
  function tell(why){{var words=why?notice.dataset[why]:'';if(notice.textContent!==words)notice.textContent=words;}
  var region=document.getElementById('nya-said'),told=said();
  function said(){{return Array.from(surface.querySelectorAll('[data-said]'),function(t){{return t.textContent;});}
  function say(){{var now=said(),fresh=now.filter(function(words){{return told.indexOf(words)<0;});told=now;if(fresh.length)region.textContent=fresh.join('. ');}
  function keep(words){{
    function byHand(){{var a=document.activeElement,t=document.createElement('textarea');t.value=words;document.body.appendChild(t);t.select();
      var isKept=document.execCommand('copy');t.remove();if(a)a.focus();if(!isKept)tell('uncopied');}
    if(navigator.clipboard)navigator.clipboard.writeText(words).catch(byHand);else byHand();}
  function isTyped(t){{return t.type==='text'||t.type==='password';}
  var sent={{},swapping=false;
  function waits(id){{return queue.some(function(m){{return m.id.split('.')[0]===id&&(m.event==='left'||m.event==='submit');});}
  function isUnsent(t){{var h=t.id.slice(0,-2);return h in sent?sent[h]!==t.value:t.value!==t.defaultValue;}
  function flush(t){{if(!isUnsent(t)||t.closest('[inert]'))return;sent[t.id.slice(0,-2)]=t.value;send(aim(t),'left',t.value);}
  function flushAll(but){{surface.querySelectorAll('input').forEach(function(t){{if(isTyped(t)&&t.id&&t!==but)flush(t);});}
  function fit(t){{if(t.maxLength<0)return;var room=t.maxLength,kept='',coder=new TextEncoder();
    for(var letter of t.value){{room-=coder.encode(letter).length;if(room<0)break;kept+=letter;}
    if(kept!==t.value)t.value=kept;}
  function swap(html,m){{
    var page=new DOMParser().parseFromString(html,'text/html'),next=page.getElementById('nya-surface');if(!next)return;
    var active=document.activeElement,id=surface.contains(active)?active.id:'',typed={{},answered=m.event==='left'||m.event==='submit'?m.id.split('.')[0]:'';
    surface.querySelectorAll('input').forEach(function(t){{if(!isTyped(t)||!t.id)return;var h=t.id.slice(0,-2);
      typed[t.id]={{type:t.type,value:t.value,isUnsent:waits(h)||isUnsent(t),start:t.selectionStart,end:t.selectionEnd};});
    var forms=document.getElementById('nya-uploads');if(forms)forms.remove();forms=page.getElementById('nya-uploads');if(forms)surface.after(forms);
    swapping=true;surface.innerHTML=next.innerHTML;swapping=false;var copied=page.getElementById('nya-copied');if(copied)keep(copied.textContent);
    var now=id&&document.getElementById(id);
    if(!now&&id){{now=surface.querySelector('[data-focused=\"1\"]');if(now&&now.tagName==='INPUT'&&isTyped(now))now=null;}
    if(now)now.focus();
    for(var k in typed){{var t=document.getElementById(k),was=typed[k],h=k.slice(0,-2);
      if(!t||t.type!==was.type){{if(!waits(h))delete sent[h];continue;}
      var isKept=t.type==='password'&&t.hasAttribute('data-filled');
      if(was.isUnsent||isKept)t.value=was.value;
      if((answered===h||!was.isUnsent)&&!waits(h)&&!isKept)delete sent[h];
      if(t===document.activeElement)t.setSelectionRange(was.start,was.end);}
    say();
  }
  function settle(){{if(!due||pressing||composing)return;var done=due;due=null;done();}
  function pump(){{if(busy||!queue.length)return;busy=true;var m=queue.shift();
    function end(html){{due=function(){{if(html)swap(html,m);busy=false;pump();};settle();}
    function lost(){{var h=m.id.split('.')[0];if((m.event==='left'||m.event==='submit')&&sent[h]===m.value&&!waits(h))delete sent[h];end('');}
    fetch('/event',{{method:'POST',headers:{{'content-type':'application/json'},body:JSON.stringify(m)})
      .then(function(r){{tell(r.ok?'':'refused');return r.ok?r.text():'';}).then(function(html){{if(html)end(html);else lost();},function(){{tell('unreachable');lost();});}
  function send(id,event,value){{queue.push({{path:location.pathname,id:id,event:event,value:value});pump();}
  function aim(t){{var h=host(t);return h?h.id+(h.dataset.seen?'.'+h.dataset.seen:''):'';}
  document.addEventListener('pointerdown',function(){{pressing=true;},true);
  function release(){{setTimeout(function(){{pressing=false;settle();},0);}
  document.addEventListener('pointerup',release,true);document.addEventListener('pointercancel',release,true);
  document.addEventListener('keydown',function(e){{if(e.key===' '&&e.target.tagName==='BUTTON')pressing=true;},true);
  document.addEventListener('keyup',function(e){{if(e.key===' ')release();},true);
  window.addEventListener('blur',release);
  surface.addEventListener('compositionstart',function(){{composing=true;});
  surface.addEventListener('compositionend',function(e){{composing=false;fit(e.target);settle();});
  surface.addEventListener('input',function(e){{if(!e.isComposing&&isTyped(e.target))fit(e.target);});
  surface.addEventListener('submit',function(e){{e.preventDefault();var b=e.submitter,a=document.activeElement;
    if(b&&b.value&&b.value!=='enter'){{flushAll(null);send(b.value,'click','');}
    else if(a&&a.tagName==='INPUT'&&isTyped(a)){{flushAll(a);sent[a.id.slice(0,-2)]=a.value;send(aim(a),'submit',a.value);}});
  surface.addEventListener('focusout',function(e){{if(!swapping&&!composing&&e.target.tagName==='INPUT'&&isTyped(e.target))flush(e.target);});
  surface.addEventListener('change',function(e){{var t=e.target;if(swapping||t.tagName!=='INPUT')return;if(!isTyped(t))flushAll(null);
    if(t.type==='checkbox')send(aim(t),'change',t.checked?'true':'false');
    else if(t.type==='radio')send(aim(t),'change','true');
    else if(t.type==='range')send(aim(t),'input',t.value);
    else if(t.type==='color')send(aim(t),'color',t.value);
    else if(isTyped(t))flush(t);});
})();
";
