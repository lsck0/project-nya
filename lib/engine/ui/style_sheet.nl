//! What the two presenters for a browser share: the look of an interface as CSS properties, the fonts, the sheet for a
//! page a program writes by hand beside its interface, and the store a pass collects its elements in.
//!
//! ```nya
//! const SHEET_FONTS: style_sheet.Font[1] = .{ .{ family = "Inter", weight = 400, address = WEB.url("inter.ttf") } };
//! let sheet := style_sheet.sheet(&style.DARK.style, &SHEET_FONTS);
//! exchange.response.html(html"<style>{sheet}</style><main class=\"nya-main\">{content}</main>")!;
//! ```
//!
//! Every colour and size is a property such as `--nya-accent`, so one sheet serves every theme. A program that chose no
//! colours of its own gets both schemes, and the browser takes the light one where the person prefers it.
//!
//! The rules are `html.Css`, which no text a person wrote gets into unread.
scope style_sheet;

const arena := scope "std/arena";
const convert := scope "std/convert";
const html := scope "std/html";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const qr := scope "std/qr";
const style := scope "engine/ui/style";
const text := scope "std/text";
const ui := scope "engine/ui";
const url := scope "std/url";
const .{ Color } := scope "std/color";
const .{ css } := html;

/// Of the outline of a QR code. A code past it is not drawn, and its label stands instead.
pub const QR_PATH_BYTES_MAX: u64 = 16384;

/// The lightness of a panel from which the browser's own controls and scrollbars are the light ones.
const LIGHT_FROM: f32 = 0.5;


/// A face the page may load. `address` is a path of this site, as a mounted asset's `WEB.url("inter.ttf")`, since the
/// policy of a page loads no other.
pub const Font := struct {
    family: String;
    weight: u32 = 400;
    address: url.Target;
};

/// One colour of a style as the page names it, `--nya-` before it.
pub const Token := struct {
    name: String;
    color: Color;
};

pub const TOKENS: u64 = 26;

/// The track stands before the ground of the page, which it fills too, so looking a colour up names the track.
pub const palette := fn(look: *ui.Style) -> Token[TOKENS] {
    return .{
        .{ name = "track", color = look.track },
        .{ name = "bg", color = look.track },
        .{ name = "panel", color = look.panel },
        .{ name = "btn", color = look.button.normal },
        .{ name = "btn-hover", color = look.button.focused },
        .{ name = "btn-press", color = look.button.pressed },
        .{ name = "btn-off", color = look.button.disabled },
        .{ name = "text", color = look.text.normal },
        .{ name = "text-strong", color = look.text.focused },
        .{ name = "text-press", color = look.text.pressed },
        .{ name = "text-off", color = look.text.disabled },
        .{ name = "dim", color = look.text_dim },
        .{ name = "danger", color = look.danger },
        .{ name = "accent", color = look.accent },
        .{ name = "line", color = look.line },
        .{ name = "ink", color = look.ink },
        .{ name = "scrim", color = look.scrim },
        .{ name = "tone-red", color = look.palette.red },
        .{ name = "tone-orange", color = look.palette.orange },
        .{ name = "tone-yellow", color = look.palette.yellow },
        .{ name = "tone-green", color = look.palette.green },
        .{ name = "tone-cyan", color = look.palette.cyan },
        .{ name = "tone-blue", color = look.palette.blue },
        .{ name = "tone-violet", color = look.palette.violet },
        .{ name = "tone-grey", color = look.palette.grey },
        .{ name = "selection", color = look.selection },
    };
};

/// The property that holds exactly this colour, `.none` for one a program mixed itself. `entries` is a `palette`, which a
/// page builds once for all its lookups.
pub const token_find := fn(entries: Slice(*Token), color: Color) -> ?String {
    for token in entries {
        if token.color == color {
            return .some(token.name);
        }
    }
    return .none;
};

/// Whether the program left every colour as it is, and so leaves light or dark to the person.
pub const palette_is_default := fn(look: *ui.Style) -> b8 {
    let chosen := palette(look);
    return tokens_are_default(chosen[..]);
};

/// The same for a `palette` that is already built.
pub const tokens_are_default := fn(entries: Slice(*Token)) -> b8 {
    let plain: ui.Style = .{};
    let given := palette(&plain);
    for index in 0 .. TOKENS {
        if entries[index].color != given[index].color {
            return false;
        }
    }
    return true;
};

/// A channel as CSS writes it, 0 to 255. One outside 0 to 1 is taken to the nearer end.
pub const channel := fn(share: f32) -> u32 {
    return convert.saturate(u32, math.round(math.clamp(share, 0.0 ..= 1.0) * 255.0));
};

/// `rgba(43,174,156,1.000)`.
pub const color_text := fn(color: Color) -> String {
    let alpha := math.clamp(color.alpha, 0.0 ..= 1.0);
    return f"rgba({channel(color.red)},{channel(color.green)},{channel(color.blue)},{alpha:.3})";
};

pub const color_css := fn(color: Color) -> html.Css {
    return css_text(color_text(color));
};

/// Words the program wrote itself, a name, a colour or a number with its decimals, as a part of a rule.
pub const css_text := fn(words: String) -> html.Css {
    let made := html.css_words(words);
    assert made is .some;
    return made.or(css"");
};

/// A size as CSS writes it, cut to a whole pixel.
pub const pixels := fn(size: f32) -> s32 {
    return convert.saturate(s32, math.truncate(size));
};

const color_rules := fn(look: *ui.Style, entries: Slice(*Token)) -> html.Css {
    let rules := html.each(entries, token_rule);
    let scheme := if look.panel.luminance() > LIGHT_FROM { css"light" } else { css"dark" };
    return css"{rules}color-scheme:{scheme};";
};

const token_rule := fn(token: *Token) -> html.Css {
    return css"--nya-{css_text(token.name)}:{color_css(token.color)};";
};

/// A look as the properties every sheet here reads, `:root{ }`.
pub const tokens := fn(look: *present.Look) -> html.Css {
    let entries := palette(&look.style);
    return tokens_with(look, entries[..], tokens_are_default(entries[..]));
};

/// `tokens` for a program that has built the `palette` of its look and knows whether that is the default one.
pub const tokens_with := fn(look: *present.Look, entries: Slice(*Token), is_default: b8) -> html.Css {
    let colors := color_rules(&look.style, entries);
    let radius := pixels(look.radius);
    let pad := pixels(math.round(look.padding * 0.5));
    let inset := pixels(look.padding);
    let focus := pixels(look.focus_bar);
    let chosen := pixels(math.round(ui.CHOSEN_SHARE * 100.0));
    let hover := pixels(math.round(present.ROW_HOVER_ALPHA * 100.0));
    let rule := pixels(look.rule);
    let tracking := pixels(look.tracking);
    let gap := pixels(look.meter_gap);
    let own := css":root{{{colors}--nya-radius:{radius}px;--nya-pad:{pad}px;--nya-inset:{inset}px;--nya-focus:{focus}px;--nya-chosen:{chosen}%;--nya-row-hover:{hover}%;--nya-rule:{rule}px;--nya-tracking:{tracking}px;--nya-meter-gap:{gap}px}
::selection{{background:var(--nya-selection);color:var(--nya-text)}
";
    if not is_default {
        return own;
    }
    let light_entries := palette(&style.LIGHT.style);
    let light := color_rules(&style.LIGHT.style, light_entries[..]);
    return css"{own}@media (prefers-color-scheme:light){{:root{{{light}}}
";
};

/// The faces, one rule each. One whose family no rule can name is left out and logged.
pub const font_faces := fn(fonts: Slice(*Font)) -> html.Css {
    return html.each(
        fonts,
        fn(font) {
            let family := html.css_words(font.family).or(css"");
            if family.view().count == 0 {
                log.warn("a font was left out of a page", .{ family = font.family, address = font.address });
                return css"";
            }
            return css"@font-face{{font-family:'{family}';font-style:normal;font-display:swap;font-weight:{font.weight};src:{html.css_address(font.address)} format('truetype')}
";
        },
    );
};

/// The tokens, the faces and the rules for a page written by hand: `nya-card`, `nya-main`, `nya-bar`, `nya-stack`,
/// `nya-row`, `nya-tabs`, `nya-alert`, `nya-table`, and the browser's own controls.
pub const sheet := fn(look: *ui.Style, fonts: Slice(*Font) = .{}) -> html.Css {
    let scaled := present.look_scale(look, 1.0);
    return css"{tokens(&scaled)}{font_faces(fonts)}{SHEET}";
};

/// The class of a widget after its `nya-`, which is its variant: `button`, `menu_item`.
pub const kind_name := fn(kind: present.Kind) -> String {
    return meta.type_info(present.Content).variants[meta.enum_value(kind)].name;
};

/// A QR code as an SVG, one unit a module and each run of dark ones a rectangle, `width` and `height` as the element's
/// attributes. `.none` where its outline is past `QR_PATH_BYTES_MAX`. Dark on light in every theme, or no camera reads it.
pub const qr_image := fn(code: *qr.Code, width: String, height: String) -> Result(?html.Safe, arena.OutOfMemory) {
    let mut path := text.Buffer.create(context.temporary);
    for y in 0 .. code.size {
        let mut x: u32 = 0;
        while x < code.size limit iterations code.size {
            if not code.is_dark(x, y) {
                x += 1;
                continue;
            }
            let mut run: u32 = 1;
            while x + run < code.size and code.is_dark(x + run, y) limit iterations code.size {
                run += 1;
            }
            path.write(f"M{x + qr.QUIET_ZONE} {y + qr.QUIET_ZONE}h{run}v1h-{run}z")!;
            if path.view().count >= QR_PATH_BYTES_MAX {
                log.warn("a qr code is too large for a page", .{ version = code.version });
                return .value(.none);
            }
            x += run;
        }
    }
    let modules := code.size + 2 * qr.QUIET_ZONE;
    return .value(
        .some(
            html"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {modules} {modules}\" width=\"{width}\" height=\"{height}\" shape-rendering=\"crispEdges\" aria-hidden=\"true\"><rect width=\"{modules}\" height=\"{modules}\" fill=\"#fff\"/><path fill=\"#000\" d=\"{path.view()}\"/></svg>",
        ),
    );
};

/// The elements of one pass, in order. One that does not fit is left out whole, and so is every one after it, so what
/// there is always ends on a closed tag. `write` copies each element into an arena of the markup's own, which `reset`
/// empties, so the pieces an element was made of can be given back from `context.temporary` as soon as it is written.
/// The last slot of `parts` is kept for the closing of `body_closed`.
pub const Markup := struct {
    memory: arena.Arena;
    parts: Slice(*mut html.Safe);
    count: u64 = 0;
    bytes: u64 = 0;
    bytes_max: u64;
    dropped: u64 = 0;
};

/// `memory` takes the list of parts and no more. The arena of the elements is reserved here and goes with `destroy`.
pub const Markup.create := fn(
    memory: *mut arena.Arena,
    parts_max: u64,
    bytes_max: u64,
    site: meta.Location = meta.caller(),
) -> Result(Markup, arena.OutOfMemory) {
    let parts := memory.push_uninitialized(html.Safe, parts_max + 1, site)!;
    // Each element is a copy of bytes, which have no alignment to pad.
    let options: arena.Options = .{ name = "ui markup", capacity_bytes = bytes_max };
    return .value(.{ memory = arena.Arena.create(options, site)!, parts, bytes_max });
};

#resource.Release
pub const Markup.destroy := fn(markup: *mut Markup) {
    markup.memory.destroy();
};

pub const Markup.reset := fn(markup: *mut Markup) {
    markup.memory.reset();
    markup.count = 0;
    markup.bytes = 0;
    markup.dropped = 0;
};

/// Whether the element is on the page. It is copied, so `part` may be given back to its arena afterwards.
pub const Markup.write := fn(markup: *mut Markup, part: html.Safe) -> b8 {
    let bytes := part.view().count;
    if markup.dropped > 0 or markup.count + 1 == markup.parts.count or bytes > markup.bytes_max - markup.bytes {
        markup.drop();
        return false;
    }
    let .value(kept) := part.copy(&mut markup.memory) else {
        markup.drop();
        return false;
    };
    markup.parts[markup.count] = kept;
    markup.count += 1;
    markup.bytes += bytes;
    return true;
};

/// The same for what is often nothing, which takes no place of the page's.
pub const Markup.write_some := fn(markup: *mut Markup, part: html.Safe) {
    if part.view().count > 0 {
        _ = markup.write(part);
    }
};

/// An element that could not be made at all: the page ends before it.
pub const Markup.drop := fn(markup: *mut Markup) {
    if markup.dropped == 0 {
        log.warn("an interface does not fit its page", .{ elements = markup.count, bytes = markup.bytes });
    }
    markup.dropped += 1;
};

pub const Markup.body := fn(markup: *Markup) -> html.Safe {
    return html.each(markup.parts[..markup.count], fn(part) *part);
};

/// The same with `closing` behind the elements, written once: the whole is one copy and not a copy of `body` in another.
pub const Markup.body_closed := fn(markup: *mut Markup, closing: html.Safe) -> html.Safe {
    markup.parts[markup.count] = closing;
    return html.each(markup.parts[..markup.count + 1], fn(part) *part);
};

const SHEET: html.Css = css"*,*::before,*::after{{box-sizing:border-box}[hidden]{{display:none!important}
html{{-webkit-text-size-adjust:100%}
body{{margin:0;min-height:100vh;background:var(--nya-bg);color:var(--nya-text);font:14px/1.6 'IBM Plex Mono',ui-monospace,'SF Mono','JetBrains Mono',Menlo,Consolas,monospace;-webkit-font-smoothing:antialiased;-moz-osx-font-smoothing:grayscale}
h1,h2,h3{{color:var(--nya-text-strong);font-weight:600;line-height:1.25;margin:0}
h1{{font-size:22px}h2,h3{{font-weight:400;text-transform:uppercase;letter-spacing:var(--nya-tracking)}h2{{font-size:15px}h3{{font-size:13px}
h2::before,h3::before{{content:'> ';color:var(--nya-dim)}
p{{margin:0}
a{{color:color-mix(in srgb,var(--nya-accent) 62%,var(--nya-text-strong));text-underline-offset:2px}
:focus-visible{{outline:2px solid var(--nya-accent);outline-offset:2px}
.nya-dim{{color:var(--nya-dim);font-size:14px}
body.nya-center{{display:grid;place-items:center;padding:40px 16px}
.nya-center>.nya-card{{width:100%;max-width:400px}
.nya-card{{background:var(--nya-panel);border:1px solid var(--nya-line);border-radius:var(--nya-radius);padding:28px;display:grid;gap:18px;box-shadow:0 1px 2px rgba(0,0,0,.12),0 12px 32px -12px rgba(0,0,0,.35)}
.nya-card>header{{display:grid;gap:6px}
.nya-main{{max-width:880px;margin:0 auto;padding:32px 16px 64px;display:grid;gap:20px}
.nya-bar{{display:flex;align-items:center;gap:6px 20px;flex-wrap:wrap;padding:10px max(16px,calc((100% - 848px) / 2));background:var(--nya-panel);border-bottom:1px solid var(--nya-line)}
.nya-bar strong{{color:var(--nya-text-strong);margin-right:8px}
.nya-bar a{{color:var(--nya-dim);text-decoration:none;font-weight:600;font-size:14px;padding:6px 0}
.nya-bar a:hover,.nya-bar a[aria-current=page]{{color:var(--nya-text-strong)}
.nya-bar a[aria-current=page]{{box-shadow:inset 0 -2px 0 var(--nya-accent)}
.nya-bar .nya-spacer{{flex:1}.nya-bar form{{display:flex;align-items:center;gap:12px;margin:0}
form{{margin:0}
.nya-stack{{display:grid;gap:14px}
.nya-row{{display:flex;flex-wrap:wrap;gap:10px;align-items:flex-end}
.nya-row>label,.nya-row>input{{flex:1 1 180px}
label{{display:grid;gap:6px;font-size:13px;font-weight:600;color:var(--nya-text)}
label small{{font-size:13px;font-weight:400;color:var(--nya-dim)}
input:not([type=checkbox]):not([type=radio]):not([type=hidden]),textarea,select{{width:100%;font:inherit;font-size:15px;font-weight:400;color:var(--nya-text);background:var(--nya-track);border:1px solid var(--nya-line);border-radius:var(--nya-radius);padding:9px 12px;min-height:40px}
input::placeholder,textarea::placeholder{{color:var(--nya-dim);opacity:1}
input:hover,textarea:hover{{border-color:color-mix(in srgb,var(--nya-text) 24%,transparent)}
input:focus,textarea:focus{{outline:none;border-color:var(--nya-accent);box-shadow:0 0 0 3px color-mix(in srgb,var(--nya-accent) 30%,transparent)}
input[aria-invalid=true]{{border-color:var(--nya-danger)}
textarea{{font-family:ui-monospace,'SF Mono','DejaVu Sans Mono',Menlo,Consolas,monospace;font-size:13px;resize:vertical}
button,.nya-button{{display:inline-flex;align-items:center;justify-content:center;gap:8px;font:inherit;font-size:14px;font-weight:600;line-height:1.2;min-height:40px;padding:9px 16px;border-radius:var(--nya-radius);cursor:pointer;color:var(--nya-text-strong);background:var(--nya-btn);border:1px solid var(--nya-line);text-decoration:none;transition:background .12s,border-color .12s,filter .12s}
button:hover,.nya-button:hover{{background:var(--nya-btn-hover)}button:active,.nya-button:active{{background:var(--nya-btn-press)}
.nya-primary{{background:var(--nya-accent);border-color:transparent;color:#fff}
.nya-primary:hover{{background:var(--nya-accent);filter:brightness(1.1)}.nya-primary:active{{background:var(--nya-accent);filter:brightness(.92)}
.nya-quiet{{background:transparent}
.nya-link{{background:none;border:0;min-height:0;padding:0;font-weight:500;color:color-mix(in srgb,var(--nya-accent) 62%,var(--nya-text-strong))}
.nya-link:hover,.nya-link:active{{background:none;text-decoration:underline}
.nya-danger{{color:var(--nya-danger)}
.nya-wide{{width:100%}
button[disabled],form[inert] button{{opacity:.55;cursor:default}
.nya-tabs{{display:flex;gap:4px;padding:4px;background:var(--nya-track);border:1px solid var(--nya-line);border-radius:calc(var(--nya-radius) + 4px)}
.nya-tabs a{{flex:1;text-align:center;padding:7px 10px;border-radius:var(--nya-radius);color:var(--nya-dim);font-weight:600;font-size:14px;text-decoration:none}
.nya-tabs a:hover{{color:var(--nya-text-strong)}
.nya-tabs a[aria-current=page]{{background:var(--nya-panel);color:var(--nya-text-strong);box-shadow:0 1px 2px rgba(0,0,0,.2)}
.nya-alert{{display:block;padding:10px 14px;border-radius:var(--nya-radius);font-size:14px;border:1px solid color-mix(in srgb,var(--nya-accent) 45%,transparent);background:color-mix(in srgb,var(--nya-accent) 12%,var(--nya-panel));color:var(--nya-text-strong)}
.nya-alert[data-kind=error]{{border-color:color-mix(in srgb,var(--nya-danger) 50%,transparent);background:color-mix(in srgb,var(--nya-danger) 12%,var(--nya-panel))}
.nya-alert:empty{{display:none}
.nya-or{{display:flex;align-items:center;gap:12px;color:var(--nya-dim);font-size:13px}
.nya-or::before,.nya-or::after{{content:'';flex:1;height:1px;background:var(--nya-line)}
.nya-footer{{text-align:center;font-size:14px;color:var(--nya-dim)}
.nya-code,pre{{font-family:ui-monospace,'SF Mono','DejaVu Sans Mono',Menlo,Consolas,monospace;font-size:13px;background:var(--nya-track);border:1px solid var(--nya-line);border-radius:var(--nya-radius);padding:10px 12px;white-space:pre-wrap;overflow-wrap:anywhere;margin:0}
table{{width:100%;border-collapse:collapse;font-size:14px}
th,td{{padding:10px 12px;border-bottom:1px solid var(--nya-line);overflow-wrap:break-word;vertical-align:middle}
th{{text-align:left;font-size:12px;font-weight:600;color:var(--nya-dim);text-transform:uppercase;letter-spacing:.04em;white-space:nowrap;overflow-wrap:normal}
tr:last-child td{{border-bottom:0}td form{{display:flex;gap:8px;flex-wrap:wrap}
.nya-table{{overflow-x:auto;border:1px solid var(--nya-line);border-radius:var(--nya-radius)}
.nya-table table{{min-width:560px}
@media (max-width:480px){{.nya-card{{padding:20px;border-radius:var(--nya-radius)}body.nya-center{{padding:16px 12px;place-items:start center}h1{{font-size:21px}}
";
