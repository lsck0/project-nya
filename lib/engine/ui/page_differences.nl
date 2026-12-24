//! Where the markup of `page` and `document` departs from what nyangine's `present_html` and `present_dom` write for the
//! same widgets, on purpose. A comparison of the two names the entry each difference falls under, and one without an
//! entry is a mistake of the port. A change here that changes the markup changes this list.
scope page_differences;

pub const Presenter := enum u8 {
    /// `engine/ui/page` beside `present_html`.
    page;
    /// `engine/ui/document` beside `present_dom`.
    document;
    both;
};

pub const Part := enum u8 {
    markup;
    style;
    script;
};

pub const Difference := struct {
    /// For the comparison's output.
    name: String;
    presenter: Presenter;
    part: Part;
    /// What nyangine writes, and what stands here.
    original: String;
    here: String;
    reason: String;
};

pub const DIFFERENCES: Difference[39] = .{
    .{
        name = "upload_form",
        presenter = .both,
        part = .markup,
        original = "the upload's button posts the form of the page, by `formaction`, `formenctype`, `formmethod` and `formnovalidate`, and `return` is its value",
        here = "a form `nya-upload-N` for each upload in `<div id=\"nya-uploads\" hidden>` behind the page's form, with `return` as a hidden field, and `form=\"nya-upload-N\"` on the file input and the button",
        reason = "the upload's route is given the file and nothing else of the page",
    },
    .{
        name = "upload_key",
        presenter = .both,
        part = .markup,
        original = "one idempotency key, of the page's form",
        here = "a key in the form of each upload as well, where the page has them",
        reason = "an upload no longer posts the page's key",
    },
    .{
        name = "upload_past_bound",
        presenter = .both,
        part = .markup,
        original = "every upload is open",
        here = "an upload past `document.UPLOADS_MAX`, or past the widgets a page takes input for, is `disabled`",
        reason = "it has no form to post",
    },
    .{
        name = "upload_script",
        presenter = .both,
        part = .script,
        original = "a submit is let through where its button has a `formaction`",
        here = "every submit of the surface is the script's, and the forms of the uploads are put in anew with each answer",
        reason = "an upload's form stands beside the surface",
    },
    .{
        name = "upload_keys",
        presenter = .page,
        part = .script,
        original = "enter and space on an upload's button go to the server as a key",
        here = "the browser presses the button",
        reason = "the server cannot send a file for a person",
    },
    .{
        name = "language",
        presenter = .page,
        part = .markup,
        original = "`<html>`",
        here = "`<html lang=\"en\">`, or the language of `Head`",
        reason = "a screen reader chooses its voice by it",
    },
    .{
        name = "language_of_head",
        presenter = .document,
        part = .markup,
        original = "always `lang=\"en\"`",
        here = "the language of `Head`",
        reason = "a page may be in another language",
    },
    .{
        name = "head_order",
        presenter = .page,
        part = .markup,
        original = "the icon before the metadata",
        here = "the metadata before the icon, as a document has it",
        reason = "both pages share one frame",
    },
    .{
        name = "header_level",
        presenter = .page,
        part = .markup,
        original = "`role=\"heading\"`",
        here = "`role=\"heading\" aria-level=\"3\"`",
        reason = "a heading without a level is read as one of the second",
    },
    .{
        name = "dropdown_state",
        presenter = .document,
        part = .markup,
        original = "`aria-haspopup` alone",
        here = "`aria-expanded` as well",
        reason = "a reader says whether the list is open",
    },
    .{
        name = "slider_name",
        presenter = .page,
        part = .markup,
        original = "the range input has no name of its own",
        here = "`aria-label` with the slider's label",
        reason = "the label beside it is text and not a `<label>`",
    },
    .{
        name = "disabled_inputs",
        presenter = .page,
        part = .markup,
        original = "a disabled slider or field has an input that can be changed, and the change is dropped",
        here = "the input is `disabled`",
        reason = "the browser says so before a person types",
    },
    .{
        name = "chart_named",
        presenter = .document,
        part = .markup,
        original = "a chart is `aria-hidden` with its label inside",
        here = "an empty `role=\"img\"` with the label as `aria-label`",
        reason = "a document cannot draw it, and a reader is told that something is missing",
    },
    .{
        name = "qr_too_large",
        presenter = .document,
        part = .markup,
        original = "a code whose outline does not fit leaves its element empty",
        here = "the label stands in its place",
        reason = "the words may still be typed",
    },
    .{
        name = "colors_rounded",
        presenter = .both,
        part = .style,
        original = "a colour of a widget is cut to a byte, one of a token rounded",
        here = "both are rounded and held within 0 to 1",
        reason = "a widget in a token's colour has the same one",
    },
    .{
        name = "panel_fill",
        presenter = .page,
        part = .style,
        original = "a panel has the style's ground whatever its `fill`",
        here = "`Panel.fill` where it is given",
        reason = "a window shows it",
    },
    .{
        name = "fonts",
        presenter = .page,
        part = .style,
        original = "the page names no face of its own",
        here = "a `@font-face` for each of `Head.fonts`",
        reason = "a page takes the fonts a document takes",
    },
    .{
        name = "flow_panel",
        presenter = .document,
        part = .markup,
        original = "a panel whose direction is a flow is written as a column",
        here = "it has the class `nya-row`, which wraps",
        reason = "its children stand beside each other in a window",
    },
    .{
        name = "password_kept",
        presenter = .page,
        part = .script,
        original = "an answer that changes a field writes its value over what was typed, a password included",
        here = "a password that was typed stays",
        reason = "the server always sends it empty",
    },
    .{
        name = "password_keys",
        presenter = .page,
        part = .script,
        original = "enter, tab and escape work in a field of text alone",
        here = "in a field for a password too, and after a key, or a button pressed by one, the focus the server gives reaches it",
        reason = "a person signs in with the keys",
    },
    .{
        name = "chart_gap",
        presenter = .page,
        part = .markup,
        original = "a line is one `<polyline>` that joins the points at either side of a value that is none, and its area a `<polygon>`",
        here = "both are a `<path>` with a stretch for each run of values, and a run of one is a dot",
        reason = "a gap in the values shows as a gap in every presenter",
    },
    .{
        name = "unsent_text",
        presenter = .document,
        part = .script,
        original = "a field's text goes out with the browser's `change`, which a field that came new with an answer never fires",
        here = "what is in a field and was not sent goes out as `left` when the field is left, and before every press",
        reason = "what was typed while an answer was on its way was lost",
    },
    .{
        name = "left",
        presenter = .page,
        part = .script,
        original = "a field sends its text as it is typed and nothing when it is left",
        here = "`left` with its text as well, and until then no answer writes over it",
        reason = "a number counts once its field is left, as in a window",
    },
    .{
        name = "covered_control",
        presenter = .document,
        part = .markup,
        original = "a control under a dialog or an open list looks like any other",
        here = "it stands in a `<div class=\"nya-covered\" inert>`",
        reason = "the interface gives it no press",
    },
    .{
        name = "covered_press",
        presenter = .both,
        part = .script,
        original = "a press goes to the place of its widget, and to whatever lies there",
        here = "it reaches its widget or nothing, and brings the widget's window forward without being spent on that",
        reason = "a press on one button must never press another",
    },
    .{
        name = "names",
        presenter = .both,
        part = .markup,
        original = "an element is `wN` by the order it was drawn in, and `kN` beside a field carries its widget's id",
        here = "an element is `w` and the sixteen digits of its widget's id, or of a key after the last widget that has one, and `k` with the same digits carries the value the page was sent with",
        reason = "a line put above a field does not become the field",
    },
    .{
        name = "view_stamp",
        presenter = .both,
        part = .markup,
        original = "`nya-view` hashes every widget and its words, and a post of another view is dropped",
        here = "a press carries what its own button said, with the titles it stands under and the words of its dialog, and there is no `nya-view`",
        reason = "a clock on the page refused every press",
    },
    .{
        name = "press_middle",
        presenter = .document,
        part = .markup,
        original = "a press of a widget that is cut off is aimed at its middle",
        here = "it is aimed at the middle of the part that shows",
        reason = "the other may be covered, and presses nothing",
    },
    .{
        name = "tab",
        presenter = .page,
        part = .script,
        original = "tab is always the server's, and its focus is a rule at an element's edge",
        here = "tab is the browser's, and after another key the browser's focus goes where the server's went",
        reason = "a person can leave the page, and a screen reader hears where they are",
    },
    .{
        name = "focused_words",
        presenter = .page,
        part = .script,
        original = "an answer changes the attributes of a focused element and leaves its words",
        here = "the words change too",
        reason = "a button that was pressed showed what it said before",
    },
    .{
        name = "covered",
        presenter = .page,
        part = .script,
        original = "tab and a reader reach what a dialog covers",
        here = "it is `inert`",
        reason = "it takes no input",
    },
    .{
        name = "scroll_buttons",
        presenter = .page,
        part = .script,
        original = "the strips beside a scrollbar's thumb do nothing while the script runs",
        here = "they page the list",
        reason = "they are there to be pressed",
    },
    .{
        name = "notice",
        presenter = .both,
        part = .markup,
        original = "an answer that refused an event, or none at all, is dropped",
        here = "a live page says so in `nya-notice`, in the words of `Head.notices`",
        reason = "a person believed it was saved",
    },
    .{
        name = "zoom",
        presenter = .page,
        part = .script,
        original = "control and the wheel scroll the page's lists",
        here = "they zoom, as everywhere in the browser",
        reason = "a person who needs larger letters asks for them so",
    },
    .{
        name = "row_named",
        presenter = .both,
        part = .markup,
        original = "the button of a table's row has no name",
        here = "`aria-labelledby` names a hidden element behind the row's cells, which has their words",
        reason = "a reader said that there is a button and not of what",
    },
    .{
        name = "states",
        presenter = .page,
        part = .markup,
        original = "a choice is `role=\"option\"` outside of a list, a dropdown is called by its value alone, and a section, a disabled button, a rule and a scrollbar say nothing of themselves",
        here = "a choice is a button with `aria-pressed`, a dropdown has its label and `aria-expanded` as a section has, a disabled button `aria-disabled`, a heat strip is an image with a name, and what is only drawn is `aria-hidden`",
        reason = "a reader is told what a person sees",
    },
    .{
        name = "announced",
        presenter = .both,
        part = .markup,
        original = "a toast and what is wrong with a field are words like others",
        here = "they are marked `data-said`, and a live page puts what is new of them into `nya-said`, a `role=\"status\"`",
        reason = "they appear where the focus is not",
    },
    .{
        name = "clipboard",
        presenter = .both,
        part = .markup,
        original = "what a page copies goes to the server's clipboard, and a paste reads it",
        here = "`nya-copied` carries it to the browser's, and a paste of a page of `page` sends the text",
        reason = "a visitor's clipboard is their own",
    },
    .{
        name = "selection",
        presenter = .both,
        part = .style,
        original = "selected text has the browser's colour",
        here = "it has `Style.selection`, and its letters the colour of plain text",
        reason = "a dim or a red letter is chosen to be read on the panel and not on it",
    },
};
