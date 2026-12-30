//! What a desktop program is driven by: a bar of menus with their submenus and shortcuts, and a palette that finds a
//! command by a few of its letters. All of them name a command, so one place in the program carries it out however it
//! was asked for.
//!
//! ```nya
//! const FILE: menu.Menu = .{ label = "File", items = &.{
//!     .{ label = "Save", command = "save", shortcut = .some(.{ key = .s, control = true }) },
//!     .{},
//!     .{ label = "Quit", command = "quit", shortcut = .some(.{ key = .q, control = true }) },
//! } };
//!
//! if let .some(picked) := interface.menu_bar("bar", &.{ FILE }) {
//!     run(picked.command);
//! }
//! if let .some(line) := interface.command_palette("commands", &mut palette, COMMANDS, &.{ FILE }) {
//!     run(line);
//! }
//! ```
//!
//! The tables are read during the call alone, so a menu with an item that greys out is made anew in each pass.
scope menu;

const input := scope "engine/input";
const hash := scope "std/hash";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const present := scope "engine/ui/present";
const text := scope "std/text";
const ui := scope "engine/ui";
const .{ Rect } := scope "std/rect";

const Interface := ui.Interface;

/// Menus of one bar.
pub const MENUS_MAX: u64 = 16;
/// A menu of the bar and the submenus under it that stand open at once.
pub const DEPTH_MAX: u64 = 4;
/// What a palette shows at once, which a glance reads.
pub const PALETTE_ROWS: u64 = 8;
pub const PALETTE_BYTES_MAX: u64 = 256;
pub const PALETTE_WIDTH: f32 = 520.0;
/// A shortcut as the keyboard names it, `Ctrl+Shift+Alt+Super+` and a key.
const CHORD_BYTES_MAX: u64 = 64;
/// Items of one list whose measures are kept from the pass over them that finds the width, for the pass that places them.
const MEASURED_MAX: u64 = 64;

/// Of the height of an item, the room for its tick or its arrow.
const MARK_SHARE: f32 = 0.4;

/// A letter found right after the last one, and one that begins a word.
const RUN_SCORE: s32 = 3;
const WORD_SCORE: s32 = 5;
/// Of a command's name over its description.
const NAME_SCORE: s32 = 10;

const PALETTE_TITLE := "Commands";
const PALETTE_HINT := "Type a command";
const PALETTE_NONE := "No command matches";

/// Of a menu. Without a label it is a line between the others.
pub const Item := struct {
    label: String = "";
    /// What the program carries out, and what the palette shows the shortcut beside.
    command: String = "";
    /// It works while the menu is closed too.
    shortcut: ?input.Chord = .none;
    /// Opens beside the item, which then is never picked itself.
    submenu: ?*Menu = .none;
    is_checked: b8 = false;
    is_disabled: b8 = false;
} requires ((submenu is .none) or (shortcut is .none));

pub const Menu := struct {
    label: String;
    items: Slice(*Item);
};

/// The menus that stand open, by the ids of what opened each.
pub const Chain := struct {
    path: u64[DEPTH_MAX] = .{};
    depth: u64 = 0;
    /// The innermost was opened by the keys, so its first item gets the focus.
    is_entering: b8 = false;
};

/// What one open list asks of the bar.
const Shown := struct {
    picked: ?*Item = .none;
    /// What hangs open off one of its items, and where.
    child: ?*Menu = .none;
    child_at: f32x2 = .{ 0.0, 0.0 };
    /// The widget of that item, which gets the focus back from the submenu.
    child_opener: u64 = 0;
    /// To the menu of the bar before or after this one.
    step: s64 = 0;
};

// Shortcuts.

/// Whether `chord` was pressed in this pass, with exactly its modifiers held. Only the first who asks is told. While a
/// field is typed into, a chord needs control, alt or super, and those the field edits with stay the field's.
pub const Interface.shortcut_take := fn(interface: *mut Interface($State, $presenter), chord: input.Chord) -> b8 {
    let state := &mut interface.state;
    let given := &mut state.given;
    if not state.is_input() or state.top().is_inert {
        return false;
    }
    let is_command := chord.control or chord.alt or chord.super;
    if state.editor.owner != 0 and (not is_command or ((chord.control or chord.super) and is_field_key(chord.key))) {
        return false;
    }
    let held := given.modifiers;
    let control := input.Modifier.left_control in held or input.Modifier.right_control in held;
    let shift := input.Modifier.left_shift in held or input.Modifier.right_shift in held;
    let alt := input.Modifier.left_alt in held or input.Modifier.right_alt in held;
    let super := input.Modifier.left_super in held or input.Modifier.right_super in held;
    if chord.control != control or chord.shift != shift or chord.alt != alt or chord.super != super {
        return false;
    }
    for index in 0 .. given.keys.count {
        if given.keys[index] == chord.key {
            given.keys.remove_swap(index);
            return true;
        }
    }
    return false;
};

const is_field_key := fn(key: input.Key) -> b8 {
    return switch key {
        case .a, .c, .v, .x, .y, .z, .left, .right, .home, .end, .backspace, .delete: { true };
        case _: { false };
    };
};

/// "Ctrl+Shift+P", as the player's keyboard names the key.
pub const chord_text := fn(chord: ?input.Chord) -> String {
    let .some(named) := chord else {
        return "";
    };
    let control := if named.control { "Ctrl+" } else { "" };
    let shift := if named.shift { "Shift+" } else { "" };
    let alt := if named.alt { "Alt+" } else { "" };
    let super := if named.super { "Super+" } else { "" };
    return f"{control}{shift}{alt}{super}{named.key.label()}";
};

/// `chord_text` written into `words`, which takes no memory, for a width to be measured. What does not fit is left out.
const chord_write := fn(words: *mut text.Fixed(CHORD_BYTES_MAX), chord: ?input.Chord) {
    words.clear();
    let .some(named) := chord else {
        return;
    };
    if named.control {
        let _ := words.append("Ctrl+");
    }
    if named.shift {
        let _ := words.append("Shift+");
    }
    if named.alt {
        let _ := words.append("Alt+");
    }
    if named.super {
        let _ := words.append("Super+");
    }
    let _ := words.append(named.key.label());
};

/// The first item of `menu` and of those under it whose shortcut was pressed.
const Interface.shortcut_find := fn(interface: *mut Interface($State, $presenter), menu: *Menu, depth: u64) -> ?*Item
requires depth < DEPTH_MAX
limit depth DEPTH_MAX
{
    for item in menu.items {
        if item.is_disabled {
            continue;
        }
        if let .some(submenu) := item.submenu {
            if depth + 1 < DEPTH_MAX and let .some(found) := interface.shortcut_find(submenu, depth + 1) {
                return .some(found);
            }
        } else if let .some(chord) := item.shortcut and interface.shortcut_take(chord) {
            return .some(item);
        }
    }
    return .none;
};

/// The shortcut an item of `menu` or of those under it gives `command`.
const shortcut_of := fn(menu: *Menu, command: String, depth: u64) -> ?input.Chord
requires depth < DEPTH_MAX
limit depth DEPTH_MAX
{
    for item in menu.items {
        if let .some(submenu) := item.submenu {
            if depth + 1 < DEPTH_MAX and let .some(chord) := shortcut_of(submenu, command, depth + 1) {
                return .some(chord);
            }
        } else if item.shortcut is .some(_) and item.command == command {
            return item.shortcut;
        }
    }
    return .none;
};

// Items.

const Entry := struct {
    label: String;
    /// Its shortcut, which `entry_place` writes beside it where it is drawn.
    shortcut: ?input.Chord = .none;
    is_checked: b8 = false;
    is_submenu: b8 = false;
    /// Its submenu stands open, or the palette has chosen it.
    is_lit: b8 = false;
};

const entry_of := fn(item: *Item) -> Entry {
    return .{
        label = item.label,
        shortcut = item.shortcut,
        is_checked = item.is_checked,
        is_submenu = item.submenu is .some(_),
    };
};

/// What measuring an entry gives, which a list does once for each of its items in a pass.
const Measured := struct {
    width: f32 = 0.0;
    /// What stands at the right of the words.
    end: f32 = 0.0;
};

/// Before the words of an item.
const Interface.entry_front := fn(interface: *mut Interface($State, $presenter)) -> f32 {
    return interface.look().padding * 3.0 + math.round(interface.item_height() * MARK_SHARE);
};

/// What stands at the right of an item.
const Interface.entry_end := fn(interface: *mut Interface($State, $presenter), entry: *Entry) -> f32 {
    let padding := interface.look().padding;
    if entry.is_submenu {
        return padding + math.round(interface.item_height() * MARK_SHARE);
    }
    let .some(_) := entry.shortcut else {
        return 0.0;
    };
    // Written where it is measured and no longer: what is drawn lives longer, and is made only where it is drawn.
    let mut words: text.Fixed(CHORD_BYTES_MAX) = .{};
    chord_write(&mut words, entry.shortcut);
    return padding * 2.0 + interface.text_width(interface.role(), words.view());
};

const Interface.entry_measure := fn(interface: *mut Interface($State, $presenter), entry: *Entry) -> Measured {
    let words := interface.text_width(interface.role(), entry.label);
    let end := interface.entry_end(entry);
    return .{ width = math.ceil(interface.entry_front() + words + end), end };
};

const Interface.entry_place := fn(
    interface: *mut Interface($State, $presenter),
    entry: *Entry,
    measured: Measured,
    site: meta.Location,
) -> ui.WidgetState {
    let bounds := interface.place(.{ measured.width, interface.item_height() }, true);
    let widget := interface.widget(entry.label, bounds, false, site);
    if widget.id == 0 or not interface.is_drawn(bounds) {
        return widget;
    }
    let room := bounds.width - interface.entry_front() - measured.end;
    let content: present.Content = .menu_item(
        .{
            hint = chord_text(entry.shortcut),
            is_checked = entry.is_checked,
            is_submenu = entry.is_submenu,
            is_lit = entry.is_lit,
        },
    );
    let label := interface.text_cut(interface.role(), entry.label, room);
    interface.draw(.{ content, bounds, state = widget, label });
    return widget;
};

// The bar.

const Interface.chain_open := fn(interface: *mut Interface($State, $presenter), title: u64, is_entering: b8) {
    interface.state.open_set(title, title);
    interface.menu.path[0] = title;
    interface.menu.depth = 1;
    interface.menu.is_entering = is_entering;
};

const Interface.chain_close := fn(interface: *mut Interface($State, $presenter)) {
    interface.state.open_close(false);
    interface.menu.depth = 0;
    interface.menu.is_entering = false;
};

/// A row of menus as wide as its container. It gives the item that was picked, by the pointer, by the keys or by its
/// shortcut, which is read whether its menu stands open or not.
///
/// While one menu is open the pointer and the arrows go on to the next ones. An item with a submenu opens it as soon as
/// the pointer rests there; the right arrow steps in and the left one out. A pick, escape and a press beside close all.
pub const Interface.menu_bar := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    menus: Slice(*Menu),
    site: meta.Location = meta.caller(),
) -> ?*Item
requires menus.count > 0 and menus.count <= MENUS_MAX
{
    let state := &mut interface.state;
    let is_input := interface.is_input();
    let mut picked: ?*Item = .none;
    if is_input {
        for menu in menus {
            picked = interface.shortcut_find(menu, 0);
            if picked is .some(_) {
                break;
            }
        }
    }
    let is_shortcut := picked is .some(_);
    if not interface.panel_begin(id, .{ direction = .row, width = ui.grow(), is_frameless = true }, site) {
        return picked;
    }

    let mut titles: u64[MENUS_MAX] = .{};
    let mut is_ours: b8 = false;
    for index in 0 .. menus.count {
        titles[index] = interface.id(menus[index].label, site);
        is_ours = is_ours or titles[index] == state.open;
    }
    // Dropdowns and context menus share the one open list.
    if not is_ours or interface.menu.path[0] != state.open {
        interface.menu.depth = 0;
    }

    let mut shown: ?u64 = .none;
    let mut shown_bounds: Rect = .{};
    let mut shown_opener: u64 = 0;
    for index in 0 .. menus.count {
        let first := state.widgets.count;
        let mut is_open := interface.menu.depth > 0 and state.open == titles[index];
        let widget := interface.title_place(menus[index].label, is_open, site);
        let bounds := interface.last_bounds();
        if is_input and widget.is_activated {
            is_open = not is_open;
            if is_open {
                interface.chain_open(titles[index], state.is_confirming);
            } else {
                interface.chain_close();
            }
        } else if interface.menu.depth > 0 and not is_open and interface.is_rested_on(&widget, bounds) {
            interface.chain_open(titles[index], false);
            is_open = true;
        }
        if is_open {
            shown = .some(index);
            shown_bounds = bounds;
            shown_opener = first;
        }
    }
    interface.panel_end();
    let bar := interface.last_bounds();

    let .some(open) := shown else {
        return picked;
    };
    state.is_open_seen = true;
    let mut step: s64 = 0;
    let mut menu: ?*Menu = .some(&menus[open]);
    let mut at: f32x2 = .{ shown_bounds.x, shown_bounds.far().y };
    let mut opener := shown_opener;
    // Each after the one it hangs off, so it has the pointer where they overlap.
    for level in 0 .. DEPTH_MAX {
        if level >= interface.menu.depth {
            break;
        }
        let .some(current) := menu else {
            // The item it hung off is gone from its menu.
            interface.menu.depth = level;
            break;
        };
        let hung := interface.menu_list(current, level, at, opener, site);
        if picked is .none {
            picked = hung.picked;
        }
        if hung.step != 0 {
            step = hung.step;
        }
        menu = hung.child;
        at = hung.child_at;
        opener = hung.child_opener;
    }
    state.last = bar;
    if not is_input {
        return picked;
    }

    let point := state.pointer.or(.{ -1.0, -1.0 });
    if picked is .some(_) {
        interface.chain_close();
        if not is_shortcut and shown_opener < state.widgets.count {
            state.focus_to(shown_opener);
        }
    } else if step != 0 {
        let next := if step > 0 { (open + 1) % menus.count } else { (open + menus.count - 1) % menus.count };
        interface.chain_open(titles[next], true);
    } else if state.given.is_pointer_pressed and not bar.contains(point) and not state.is_claimed(point) {
        interface.chain_close();
    }
    return picked;
};

/// The pointer moved and rests on what it gave the focus.
const Interface.is_rested_on := fn(
    interface: *Interface($State, $presenter),
    widget: *ui.WidgetState,
    bounds: Rect,
) -> b8 {
    let is_moved := interface.is_input() and interface.state.given.has_pointer_moved;
    let is_inside := if let .some(point) := interface.pointer() { bounds.contains(point) } else { false };
    return is_moved and widget.is_focused and is_inside;
};

const Interface.title_place := fn(
    interface: *mut Interface($State, $presenter),
    label: String,
    is_open: b8,
    site: meta.Location,
) -> ui.WidgetState {
    // A tab's room, since a title never shows the mark of a choice.
    let chrome := interface.selectable_chrome(true);
    let width := math.ceil(interface.text_width(interface.role(), label)) + chrome;
    let bounds := interface.place(.{ width, interface.item_height() }, false);
    let widget := interface.widget(label, bounds, false, site);
    interface.choice_draw(.selectable(.{ is_on = is_open, is_tab = true }), &widget, bounds, label, chrome);
    return widget;
};

/// The list of `menu` at `at`, the one at `level` of those that are open. `opener` is the widget it hangs off.
const Interface.menu_list := fn(
    interface: *mut Interface($State, $presenter),
    menu: *Menu,
    level: u64,
    at: f32x2,
    opener: u64,
    site: meta.Location,
) -> Shown
requires level < DEPTH_MAX
{
    let state := &mut interface.state;
    let is_input := interface.is_input();
    let mut shown: Shown = .{};
    let mut width: f32 = 0.0;
    let mut measured: Measured[MEASURED_MAX] = .{};
    for index in 0 .. menu.items.count {
        let item := &menu.items[index];
        if item.label == "" {
            continue;
        }
        let entry := entry_of(item);
        let size := interface.entry_measure(&entry);
        width = math.max(width, size.width);
        if index < MEASURED_MAX {
            measured[index] = size;
        }
    }
    let insets := state.insets(&.{});
    let under: Rect = .{ x = at.x, y = at.y, width = width + insets.before.x + insets.after.x };
    // A submenu named as the menu it is in is another panel: the level and the menu say which, not a string made of them.
    let around := interface.identity();
    interface.identity_set(ui.id_named(ui.id_ordinal(around, level), menu.label));
    if not interface.float_begin("list", .{}, under, site) {
        interface.identity_set(around);
        return shown;
    }
    let padding := interface.look().padding;
    for index in 0 .. menu.items.count {
        let item := &menu.items[index];
        if item.label == "" {
            interface.separator();
            continue;
        }
        let id := interface.id(item.label, site);
        let first := state.widgets.count;
        let is_unfolded := interface.menu.depth > level + 1 and interface.menu.path[level + 1] == id;
        let mut entry := entry_of(item);
        entry.is_lit = entry.is_submenu and is_unfolded and not item.is_disabled;
        let size := if index < MEASURED_MAX { measured[index] } else { interface.entry_measure(&entry) };
        state.disabled_depth += if item.is_disabled { 1 } else { 0 };
        let widget := interface.entry_place(&entry, size, site);
        state.disabled_depth -= if item.is_disabled { 1 } else { 0 };
        let bounds := interface.last_bounds();
        if entry.is_lit {
            shown.child = item.submenu;
            shown.child_at = .{ bounds.far().x + padding, bounds.y - padding };
            shown.child_opener = first;
        }
        // A disabled one takes no keys and is in nobody's way.
        if not is_input or state.widgets.count == first {
            continue;
        }

        let mut is_focused := widget.is_focused;
        if interface.menu.is_entering and level + 1 == interface.menu.depth {
            state.focus_to(first);
            interface.menu.is_entering = false;
            is_focused = true;
        }
        let is_rested_on := interface.is_rested_on(&widget, bounds);
        let is_right := is_focused and interface.press_take(.right);
        let is_left := is_focused and interface.press_take(.left);
        if entry.is_submenu {
            if (widget.is_activated or is_rested_on or is_right) and level + 1 < DEPTH_MAX {
                interface.menu.path[level + 1] = id;
                // What the item already has open stays, so the pointer passing over it folds nothing.
                interface.menu.depth = if is_unfolded { interface.menu.depth } else { level + 2 };
                interface.menu.is_entering = is_right or (widget.is_activated and state.is_confirming);
                shown.child = item.submenu;
                shown.child_at = .{ bounds.far().x + padding, bounds.y - padding };
                shown.child_opener = first;
            }
        } else {
            if widget.is_activated {
                shown.picked = .some(item);
            }
            if is_rested_on {
                // Whatever another item had open folds.
                interface.menu.depth = math.min(interface.menu.depth, level + 1);
                shown.child = .none;
            }
            if is_right {
                shown.step = 1;
            }
        }
        if is_left and level > 0 {
            interface.menu.depth = level;
            state.focus_to(opener);
        } else if is_left {
            shown.step = -1;
        }
    }
    interface.panel_end();
    interface.identity_set(around);
    return shown;
};

// The palette.

/// What a palette offers. The commands of a console are these.
pub const Command := struct {
    name: String;
    /// How it is written with its arguments, "spawn <kind> [count]".
    usage: String = "";
    description: String = "";
};

/// The program's, from pass to pass.
pub const Palette := struct {
    /// The program sets it; escape, a press beside and a pick clear it.
    is_open: b8 = false;
    /// The letters of a command and after a space its arguments.
    query: text.Fixed(PALETTE_BYTES_MAX) = .{};
    /// The row return picks.
    chosen: u64 = 0;
    is_shown: b8 = false;
    /// The field has not had the keyboard yet.
    is_entering: b8 = false;
    /// The rows for `matches_key`, made when the query or the tables changed and not in every pass.
    matches: list.Fixed(Match, PALETTE_ROWS) = .{};
    matches_key: u64 = 0;
    has_matches: b8 = false;
};

/// How well `words` holds the letters of `query` in their order, whatever their case, `.none` where it does not.
/// Letters that follow each other and those that begin a word count for more.
pub const match_score := fn(query: String, words: String) -> ?s32 {
    let mut letters := text.folded(query);
    let mut wanted := letters.next();
    let mut score: s32 = 0;
    let mut is_run: b8 = false;
    let mut is_start: b8 = true;
    for character in text.folded(words) {
        let .some(letter) := wanted else {
            break;
        };
        if character == letter {
            score += 1;
            score += if is_run { RUN_SCORE } else { 0 };
            score += if is_start { WORD_SCORE } else { 0 };
            wanted = letters.next();
            is_run = true;
        } else {
            is_run = false;
        }
        is_start = character == ' ' or character == '_' or character == '-';
    }
    return if wanted is .none { .some(score) } else { .none };
};

/// A row of the palette. `index` is of the command in the table the palette was given, which a row outlasts the pass
/// that made it, where a pointer into the table would not.
pub const Match := struct {
    index: u64;
    score: s32;
    shortcut: ?input.Chord = .none;
};

const command_score := fn(command: *Command, query: String) -> ?s32 {
    if let .some(by_name) := match_score(query, command.name) {
        return .some(by_name + NAME_SCORE);
    }
    return match_score(query, command.description);
};

/// What `matches_of` was asked: the name typed and every byte the rows are made of, the names and descriptions of the
/// commands and the commands and shortcuts of the menus, so a table that changes in any place is read again at the next
/// key, at the cost of a pass over those bytes and not of scoring each command.
const matches_key_of := fn(name: String, commands: Slice(*Command), menus: Slice(*Menu)) -> u64 {
    let mut key := hash.fnv1a(name.bytes());
    key = ui.id_ordinal(key, commands.count);
    for command in commands {
        key = hash.fnv1a(command.name.bytes(), key);
        key = ui.id_ordinal(key, command.name.count);
        key = hash.fnv1a(command.description.bytes(), key);
        key = ui.id_ordinal(key, command.description.count);
    }
    key = ui.id_ordinal(key, menus.count);
    for menu in menus {
        key = menu_key_of(menu, key, 0);
    }
    return key;
};

/// `key` with the commands and the shortcuts of the items of `menu` and of those under it taken in.
const menu_key_of := fn(menu: *Menu, key: u64, depth: u64) -> u64
requires depth < DEPTH_MAX
limit depth DEPTH_MAX
{
    let mut folded := ui.id_ordinal(key, menu.items.count);
    for item in menu.items {
        if let .some(submenu) := item.submenu {
            if depth + 1 < DEPTH_MAX {
                folded = menu_key_of(submenu, folded, depth + 1);
            }
            continue;
        }
        folded = hash.fnv1a(item.command.bytes(), folded);
        folded = ui.id_ordinal(folded, item.command.count);
        if let .some(chord) := item.shortcut {
            folded = hash.of_seeded(chord, folded);
        }
    }
    return folded;
};

/// The shortcut an item of any of `menus` gives `command`.
const shortcut_in := fn(menus: Slice(*Menu), command: String) -> ?input.Chord {
    for menu in menus {
        if let .some(chord) := shortcut_of(menu, command, 0) {
            return .some(chord);
        }
    }
    return .none;
};

/// The best first, equal ones as they were given.
const matches_of := fn(
    commands: Slice(*Command),
    menus: Slice(*Menu),
    query: String,
) -> list.Fixed(Match, PALETTE_ROWS) {
    let mut matches: list.Fixed(Match, PALETTE_ROWS) = .{};
    for index in 0 .. commands.count {
        let command := &commands[index];
        let .some(score) := command_score(command, query) else {
            continue;
        };
        let mut place := matches.count;
        while place > 0 and matches[place - 1].score < score limit iterations PALETTE_ROWS {
            place -= 1;
        }
        if place == PALETTE_ROWS {
            continue;
        }
        if matches.count == PALETTE_ROWS {
            matches.truncate(PALETTE_ROWS - 1);
        }
        let row: Match = .{ index, score, shortcut = shortcut_in(menus, command.name) };
        let is_kept := matches.insert(place, row) is .value(_);
        assert is_kept;
    }
    return matches;
};

/// A dialog with a field and under it the commands that fit what is typed, each with its shortcut from `menus`. The
/// arrows choose, and return or a click picks. It gives the line to run, the command's name and the arguments as they
/// were typed, which lasts as long as `context.temporary`.
pub const Interface.command_palette := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    palette: *mut Palette,
    commands: Slice(*Command),
    menus: Slice(*Menu) = .{},
    site: meta.Location = meta.caller(),
) -> ?String {
    let is_input := interface.is_input();
    if is_input and palette.is_open and not palette.is_shown {
        *palette = .{ is_open = true, is_shown = true, is_entering = true };
    }
    let mut line: ?String = .none;
    let dialog: ui.Panel = .{ title = PALETTE_TITLE, anchor = .center };
    if interface.modal_begin(id, dialog, true, &mut palette.is_open, site) {
        let width := math.min(PALETTE_WIDTH, interface.state.safe.width / interface.scale());
        let panel: ui.Panel = .{ width = ui.fixed(width), is_frameless = true, overflow = .wrap };
        if interface.panel_begin("palette", panel) {
            line = interface.palette_fill(palette, commands, menus, site);
            interface.panel_end();
        }
        interface.panel_end();
    }
    if is_input and not palette.is_open {
        // The next opening begins afresh.
        palette.is_shown = false;
    }
    return line;
};

const Interface.palette_fill := fn(
    interface: *mut Interface($State, $presenter),
    palette: *mut Palette,
    commands: Slice(*Command),
    menus: Slice(*Menu),
    site: meta.Location,
) -> ?String {
    let state := &mut interface.state;
    let was_typing := interface.is_typing();
    let is_up := was_typing and state.given.has_key(.up);
    let is_down := was_typing and state.given.has_key(.down);

    // A dialog that slides in may leave its widgets out of its first pass.
    let first := state.widgets.count;
    let options: ui.TextInput = .{ placeholder = PALETTE_HINT, is_typing_started = palette.is_entering };
    if interface.text_input("##command", &mut palette.query, options) {
        palette.chosen = 0;
    }
    let is_submitted := interface.is_submitted();
    if interface.is_input() and state.widgets.count > first {
        palette.is_entering = false;
    }
    if interface.is_escaped() {
        palette.is_open = false;
    }

    // The first word is the name, and what follows goes into the line as it was typed.
    let query := palette.query.view();
    let name_end := text.find(query, " ").or(query.count);
    let key := matches_key_of(query[..name_end], commands, menus);
    if not palette.has_matches or palette.matches_key != key {
        palette.matches = matches_of(commands, menus, query[..name_end]);
        palette.matches_key = key;
        palette.has_matches = true;
    }
    let matches := &palette.matches;
    if matches.count == 0 {
        interface.label(PALETTE_NONE, interface.look().style.text_dim);
        return .none;
    }
    let mut chosen := math.min(palette.chosen, matches.count - 1);
    if is_up {
        chosen = (chosen + matches.count - 1) % matches.count;
    } else if is_down {
        chosen = (chosen + 1) % matches.count;
    }
    let mut hit: ?u64 = .none;
    for index in 0 .. matches.count {
        let command := &commands[matches[index].index];
        let entry: Entry = .{ label = command.name, shortcut = matches[index].shortcut, is_lit = index == chosen };
        let size := interface.entry_measure(&entry);
        let widget := interface.entry_place(&entry, size, site);
        if widget.is_focused and not was_typing {
            chosen = index;
        }
        if widget.is_activated {
            hit = .some(index);
        }
    }
    palette.chosen = chosen;
    let shown := &commands[matches[chosen].index];
    interface.label(if shown.usage != "" { shown.usage } else { shown.name });
    if shown.description != "" {
        interface.label(shown.description, interface.look().style.text_dim);
    }
    if hit is .none and is_submitted {
        hit = .some(chosen);
    }
    let .some(index) := hit else {
        return .none;
    };
    palette.is_open = false;
    return .some(f"{commands[matches[index].index].name}{query[name_end..]}");
};
