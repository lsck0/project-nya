//! A dialog that opens a file, names one to save or chooses a folder. It is made of the other widgets alone, so it
//! stands wherever they do, a terminal included.
//!
//! ```nya
//! let mut images := file_picker.Picker.create(.{ extensions = .{ "png", "jpg" } }, memory)!;
//! defer images.destroy();
//!
//! if interface.button("open image") {
//!     images.is_open = true;
//! }
//! if let .some(path) := interface.file_picker("open image", &mut images) {
//!     image_load(path)!;
//! }
//! ```
//!
//! A directory is read when it is entered, so a pass that stayed where it was asks nothing of the disk. A file counts as
//! picked in the listing when its name is the one in the name field, so a press, a typed name and a sort never disagree.
//! What goes wrong is a `Problem`, shown under the listing.
scope file_picker;

const arena := scope "std/arena";
const file := scope "std/file";
const hash := scope "std/hash";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const paths := scope "std/path";
const slice := scope "std/slice";
const text := scope "std/text";
const time := scope "std/time";
const ui := scope "engine/ui";
const zone := scope "std/time/zone";

const Interface := ui.Interface;

pub const PATH_BYTES_MAX: u64 = 4095;

/// What file systems allow one name.
pub const NAME_BYTES_MAX: u64 = 255;

/// The entries of one directory that are listed. The picker says how many were left out.
pub const ENTRIES_MAX: u64 = 2048;

/// The directories last picked from.
pub const RECENT_MAX: u64 = 4;

/// The deepest parts of the path that the trail shows.
pub const CRUMBS_MAX: u64 = 12;

// Sizes at scale 1.

/// 80 cells of a terminal.
pub const WIDTH: f32 = 640.0;
pub const SIZE_WIDTH: f32 = 90.0;
pub const MODIFIED_WIDTH: f32 = 160.0;

/// The rows of the listing, and the fewest it shrinks to where the window is too low for the dialog.
pub const ROWS: f32 = 12.0;
pub const ROWS_MIN: f32 = 3.0;

/// The passes until a new number of rows has reached the size of the dialog: one for each container between the two, both
/// passes of a frame, and some more. Measured sooner, the listing would swing.
const SETTLE_PASSES: u32 = 8;

const LISTING_BYTES_MAX: u64 = 67108864;

/// Within what every `Instant` can be moved to any zone.
const INSTANT_SECONDS_MAX: s64 = 9200000000;

const TRAIL := "crumbs";
/// What stands for the root of a path, since the trail puts slashes between its parts itself.
const ROOT_LABEL := "root";

/// Reserved on Windows whatever ending follows, so `con.txt` is no file there.
const DEVICES: String[22] = .{
    "con",
    "prn",
    "aux",
    "nul",
    "com1",
    "com2",
    "com3",
    "com4",
    "com5",
    "com6",
    "com7",
    "com8",
    "com9",
    "lpt1",
    "lpt2",
    "lpt3",
    "lpt4",
    "lpt5",
    "lpt6",
    "lpt7",
    "lpt8",
    "lpt9",
};

/// A header button's words for each column and each mark: none, ascending, descending, after the name's `##`.
const HEADER_MARKS: u64 = 3;
const HEADER_LABELS: String[meta.values(Column).count * HEADER_MARKS] = .{
    "name##name",
    "name ^##name",
    "name v##name",
    "size##size",
    "size ^##size",
    "size v##size",
    "modified##modified",
    "modified ^##modified",
    "modified v##modified",
};
const COLUMN_WIDTHS: f32[meta.values(Column).count] = .{ 0.0, SIZE_WIDTH, MODIFIED_WIDTH };
const COLUMN_ALIGNS: ui.Align[meta.values(Column).count] = .{ .start, .end, .start };

const PICKER: live.Kind = .{
    name = "file picker",
    numbers = .{ .{ name = "entries" }, .{ name = "left out" }, .{ name = "listings" } },
};
const NUMBER_ENTRIES: u64 = 0;
const NUMBER_LEFT_OUT: u64 = 1;
const NUMBER_LISTINGS: u64 = 2;

pub const Mode := enum u8 {
    /// A file that is there.
    open;
    /// A name in the listed directory that every system can write.
    save;
    /// The listed directory itself.
    folder;
};

pub const Column := enum u8 {
    name;
    size;
    modified;
};

pub const Options := struct {
    mode: Mode = .open;
    /// Empty takes one from the mode.
    title: String = "";
    /// The files that are listed, with or without the dot and in any case; empty for all. A name to save that has none
    /// of them gets the first.
    extensions: Slice(*String) = .{};
    /// Asked first. The picker stands in where it cannot be shown.
    system: ?*mut SystemDialog = .none;
};

/// The system's own dialog, given by the module that can show one.
pub const SystemDialog := struct {
    /// Shows it for the picker, which has to stay where it is until `Picker.answer`.
    ask: fn(dialog: *mut SystemDialog, picker: *mut Picker) -> Result(void, SystemError);
};

pub const SystemError := union {
    /// Why it cannot be shown.
    unavailable: String;
};

pub const SystemAnswer := union {
    picked: String;
    cancelled;
    failed;
};

const Turn := enum u8 {
    /// The system's dialog has not been asked.
    idle;
    waiting;
    picked;
    /// The picker stands in for it.
    here;
    /// The program closed the picker while the dialog was up. Its answer goes nowhere, unless the picker opens again.
    stale;
};

const Entry := struct {
    name: String;
    /// The name without regard to case, which orders the list.
    folded: String = "";
    is_directory: b8;
    /// `.none` where the system does not tell.
    information: ?file.Information;
    /// What the row shows, made when the row is first drawn and kept in the listing arena with the entry.
    is_text_made: b8 = false;
    label: String = "";
    size_text: String = "";
    modified_text: String = "";
};

pub const NameFault := enum u8 {
    /// `.` and `..`.
    folder;
    control;
    forbidden;
    /// A dot or a space at the end, which Windows drops.
    ending;
    device;
    too_long;
};

/// What is said under the listing.
pub const Problem := union {
    /// The system's reason.
    cannot_list: String;
    /// The entry.
    cannot_open: String;
    /// The system's reason.
    cannot_read: String;
    nothing_chosen;
    name: NameFault;
    path_too_long;
    no_file;
    is_folder;
    /// The next press replaces it.
    exists;
    out_of_memory;
};

/// The state of a picker, which the program keeps from pass to pass.
pub const Picker := struct {
    options: Options;
    /// The program opens it. Cancel, escape and a pick close it.
    is_open: b8 = false;
    shows_hidden: b8 = false;
    sort: Column = .name;
    is_descending: b8 = false;
    problem: ?Problem = .none;

    /// The directory listed.
    directory: text.Buffer;
    /// The name field.
    name: text.Buffer;
    /// What was picked last.
    picked: text.Buffer;

    /// The path field, which may hold what leads nowhere yet.
    field: text.Buffer;
    /// The path the person was asked about, whether to replace it.
    replacing: text.Buffer;

    /// Holds the entries, their names and the text of their rows, and is emptied for each listing.
    listing: arena.Arena;
    entries: Slice(*mut Entry) = .{};
    left_out: u64 = 0;
    /// What the entries are of.
    listed: text.Buffer;
    is_listed: b8 = false;
    listed_hidden: b8 = false;
    listed_sort: Column = .name;
    listed_descending: b8 = false;
    /// The machine's, read once with the first listing, which never changes while the picker lives.
    place: zone.Zone = .{};
    is_place_read: b8 = false;
    /// Holds `place`: the arena the picker was made with.
    memory: *mut arena.Arena;

    recent: text.Buffer[RECENT_MAX];
    recent_count: u64 = 0;
    recent_shown: u64 = 0;

    rows: f32 = ROWS;
    rows_passes: u32 = 0;
    /// How many passes the trail is still held at its end.
    trail_passes: u32 = 0;
    turn: Turn = .idle;
    object: live.Object;
};

/// `memory` holds the paths and the names that are typed.
pub const Picker.create := fn(
    options: Options,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Picker, arena.OutOfMemory) {
    let listing := arena.Arena.create(.{ name = "file picker listing", capacity_bytes = LISTING_BYTES_MAX }, site)!;
    let object := context.live.open(&PICKER, options.title, site);
    context.live.capacity_set(object, NUMBER_ENTRIES, ENTRIES_MAX);
    let empty := text.Buffer.create(memory, site);
    return .{
        options,
        directory = empty,
        name = empty,
        picked = empty,
        field = empty,
        replacing = empty,
        listing,
        listed = empty,
        memory,
        recent = .{ empty, empty, empty, empty },
        object,
    };
};

#resource.Release
pub const Picker.destroy := fn(picker: *mut Picker, site: meta.Location = meta.caller()) {
    picker.listing.destroy(site);
    context.live.close(picker.object, site);
};

/// Lists `directory` from the next pass on. Without it a picker starts in the working directory.
pub const Picker.start_in := fn(picker: *mut Picker, directory: String) -> Result(void, arena.OutOfMemory) {
    buffer_set(&mut picker.directory, directory)!;
    picker.is_listed = false;
};

/// Fills in the name field.
pub const Picker.name_set := fn(picker: *mut Picker, name: String) -> Result(void, arena.OutOfMemory) {
    buffer_set(&mut picker.name, name)!;
    picker.question_drop();
};

/// `value` may not lie in the buffer.
const buffer_set := fn(buffer: *mut text.Buffer, value: String) -> Result(void, arena.OutOfMemory) {
    buffer.reset();
    buffer.write(value)!;
};

/// Forgets the problem, and with it the leave to replace a file.
const Picker.question_drop := fn(picker: *mut Picker) {
    picker.problem = .none;
    picker.replacing.reset();
};

// Names.

const Picker.extension_first := fn(picker: *Picker) -> String {
    let first := picker.options.extensions[0];
    return text.strip_prefix(first, ".").or(first);
};

/// Whether `name` ends in one of the extensions, or there are none. A name that is nothing but an ending is a hidden file
/// without one.
const Picker.is_listed_name := fn(picker: *Picker, name: String) -> b8 {
    if picker.options.extensions.count == 0 {
        return true;
    }
    let bytes := name.bytes();
    for extension in picker.options.extensions {
        let ending := text.strip_prefix(*extension, ".").or(*extension);
        if name.count <= ending.count + 1 {
            continue;
        }
        let start := name.count - ending.count;
        if bytes[start - 1] == '.' and text.equal_ignore_ascii_case(bytes[start..], ending.bytes()) {
            return true;
        }
    }
    return false;
};

/// Why some system could not write a file of this name. Refused on all of them, so a file saved on one opens on others.
pub const name_fault := fn(name: String) -> ?NameFault
requires name.count > 0
{
    if name.count > NAME_BYTES_MAX {
        return .some(.too_long);
    }
    if name == "." or name == ".." {
        return .some(.folder);
    }
    for byte in name.bytes() {
        if text.is_control(*byte) {
            return .some(.control);
        }
        switch *byte {
            case '<', '>', ':', '"', '/', '\\', '|', '?', '*': {
                return .some(.forbidden);
            };
            case _: {};
        }
    }
    if text.ends_with(name, ".") or text.ends_with(name, " ") {
        return .some(.ending);
    }
    let (stem, _) := text.cut(name, '.').or((name, ""));
    for device in &DEVICES {
        if text.equal_ignore_ascii_case(stem, *device) {
            return .some(.device);
        }
    }
    return .none;
};

/// Directories come first, whatever the column and the direction.
const Entry.is_before := fn(entry: *Entry, other: *Entry, sort: Column, is_descending: b8) -> b8 {
    if entry.is_directory != other.is_directory {
        return entry.is_directory;
    }
    let mut order: Order = .equal;
    // An entry the system tells nothing of counts as empty and as old as can be.
    switch sort {
        case .name: {};
        case .size: {
            order = entry.size_bytes().compare(&other.size_bytes());
        };
        case .modified: {
            order = entry.modified().compare(&other.modified());
        };
    }
    if order == .equal {
        order = entry.folded.compare(&other.folded);
    }
    if order == .equal {
        // Names that differ only in case keep one order.
        order = entry.name.compare(&other.name);
    }
    return order == (if is_descending { .greater } else { .less });
};

const Entry.size_bytes := fn(entry: *Entry) -> u64 {
    return if let .some(known) := entry.information { known.size_bytes } else { 0 };
};

const Entry.modified := fn(entry: *Entry) -> time.Instant {
    return if let .some(known) := entry.information { known.modified } else { time.EPOCH };
};

/// Makes the words of the row once, in `listing`, which the entry lives in: they are fixed until the next listing.
const Entry.row_text_make := fn(
    entry: *mut Entry,
    listing: *mut arena.Arena,
    place: *zone.Zone,
) -> Result(void, arena.OutOfMemory) {
    let has_size := not entry.is_directory and entry.information is .some(_);
    let shown := name_shown(entry.name);
    entry.label = (if entry.is_directory { f"{shown}/" } else { shown }).copy(listing)!;
    entry.size_text = (if has_size { text.byte_size(entry.size_bytes()) } else { "" }).copy(listing)!;
    entry.modified_text = modified_text(place, entry.modified()).copy(listing)!;
    entry.is_text_made = true;
};

/// Empty where there is no time worth reading.
const modified_text := fn(place: *zone.Zone, instant: time.Instant) -> String {
    let seconds := math.div_truncate((instant - time.EPOCH).nanoseconds(), 1000000000);
    if instant == time.EPOCH or math.abs(seconds) >= INSTANT_SECONDS_MAX {
        return "";
    }
    let shown := place.local(instant).civil;
    return f"{shown.date} {shown.time.hour:0>2}:{shown.time.minute:0>2}";
};

// The disk.

const Found := union {
    nothing;
    directory;
    file;
    /// A device, a pipe or a socket.
    other;
    /// The system's reason why it cannot tell.
    refused: String;
};

const reason_of := fn(failure: file.Error) -> String {
    return switch failure {
        case .not_found(missing): { missing.reason() };
        case .failed(refusal): { refusal.reason() };
    };
};

const look_up := fn(path: String) -> Found {
    return switch file.information(path) {
        case .value(status): {
            switch status.kind {
                case .file: { .file };
                case .directory: { .directory };
                case .link, .other: { .other };
            }
        };
        case .error(.not_found(_)): { .nothing };
        case .error(.failed(refusal)): { .refused(refusal.reason()) };
    };
};

/// `path` seen from the listed directory, in `context.temporary`; `.none` where it is too long.
const Picker.resolve := fn(picker: *Picker, path: String) -> Result(?String, arena.OutOfMemory) {
    let whole := paths.join(context.temporary, picker.directory.view(), path)!;
    return if whole.count <= PATH_BYTES_MAX { .some(whole) } else { .none };
};

/// Goes to the directory that `path` names. False where it names none, and then nothing changed. `moves_field` puts the
/// path into its field as well, which must not happen to the person typing there.
const Picker.enter := fn(picker: *mut Picker, path: String, moves_field: b8) -> Result(b8, arena.OutOfMemory) {
    let .some(target) := picker.resolve(path)! else {
        return false;
    };
    if not (look_up(target) is .directory) {
        return false;
    }
    buffer_set(&mut picker.directory, target)!;
    if moves_field {
        buffer_set(&mut picker.field, target)!;
    }
    picker.question_drop();
    if picker.is_stale() {
        picker.list()!;
    }
    return true;
};

const Picker.is_stale := fn(picker: *Picker) -> b8 {
    return not picker.is_listed
        or picker.directory.view() != picker.listed.view()
        or picker.shows_hidden != picker.listed_hidden;
};

/// Reads the directory. It counts as listed also after a failure, so one that cannot be read is tried once and not in
/// every pass.
@trace("ui.file_picker.list")
const Picker.list := fn(picker: *mut Picker) -> Result(void, arena.OutOfMemory) {
    buffer_set(&mut picker.listed, picker.directory.view())!;
    picker.is_listed = true;
    picker.listed_hidden = picker.shows_hidden;
    picker.trail_passes = SETTLE_PASSES;
    picker.entries = .{};
    picker.left_out = 0;
    picker.question_drop();
    picker.listing.reset();
    context.live.add(picker.object, NUMBER_LISTINGS);
    context.live.set(picker.object, NUMBER_ENTRIES, 0);
    context.live.set(picker.object, NUMBER_LEFT_OUT, 0);

    if not picker.is_place_read {
        switch zone.local(picker.memory) {
            case .value(place): {
                picker.place = place;
                picker.is_place_read = true;
            };
            case .error(failure): {
                log.debug("the file picker shows times in UTC", .{ failure = f"{failure:?}" });
            };
        }
    }
    let directory := switch file.Directory.open(picker.listed.view(), &mut picker.listing) {
        case .value(opened): { opened };
        case .error(failure): {
            let reason := reason_of(failure);
            picker.problem = .some(.cannot_list(reason));
            context.live.failed(picker.object, reason);
            log.warn("a directory cannot be listed", .{ reason });
            return;
        };
    };

    let room := math.min(directory.names.count, ENTRIES_MAX);
    let entries := picker.listing.push_uninitialized(Entry, room)!;
    let mut count: u64 = 0;
    for item in directory.entries() {
        let .value(name) := item else {
            // A name that is no text can be neither shown nor typed.
            picker.left_out += 1;
            continue;
        };
        if not picker.shows_hidden and text.starts_with(name, ".") {
            continue;
        }
        if count == ENTRIES_MAX {
            // Not asked about on the disk, which for a million of them would hold up the window.
            picker.left_out += 1;
            continue;
        }
        let .some(entry) := picker.entry_read(name)! else {
            continue;
        };
        entries[count] = entry;
        entries[count].folded = text.to_folded(&mut picker.listing, name)!;
        count += 1;
    }
    picker.entries = entries[..count];
    picker.sort_entries();
    context.live.set(picker.object, NUMBER_ENTRIES, count);
    context.live.set(picker.object, NUMBER_LEFT_OUT, picker.left_out);
};

/// `.none` for what this picker does not list. A link is what it leads to, since that is what entering or opening it
/// reaches; one that leads nowhere is a file nothing is known of.
const Picker.entry_read := fn(picker: *Picker, name: String) -> Result(?Entry, arena.OutOfMemory) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let path := paths.join(context.temporary, picker.listed.view(), name)!;
    let information: ?file.Information = switch file.information(path) {
        case .value(status): { .some(status) };
        case .error(_): { .none };
    };
    let is_directory := if let .some(known) := information { known.kind == .directory } else { false };
    if not is_directory and (picker.options.mode == .folder or not picker.is_listed_name(name)) {
        return .none;
    }
    return .some(.{ name, is_directory, information });
};

const Picker.sort_entries := fn(picker: *mut Picker) {
    let sort := picker.sort;
    let is_descending := picker.is_descending;
    slice.sort_by(picker.entries, fn[sort, is_descending](left, right) left.is_before(right, sort, is_descending));
    picker.listed_sort = sort;
    picker.listed_descending = is_descending;
};

/// Before the first listing the directory is whatever the program wrote. Every path is seen from it, so it is made
/// absolute.
const Picker.start := fn(picker: *mut Picker) -> Result(void, arena.OutOfMemory) {
    if not paths.is_absolute(picker.directory.view()) {
        let given := if picker.directory.count == 0 { "." } else { picker.directory.view() };
        switch file.absolute(given, context.temporary) {
            case .value(whole): {
                if whole.count <= PATH_BYTES_MAX {
                    buffer_set(&mut picker.directory, whole)!;
                }
            };
            case .error(failure): {
                log.warn("the file picker cannot find where it starts", .{ reason = reason_of(failure) });
            };
        }
    }
    if not picker.enter(picker.directory.view(), true)! {
        picker.list()!;
    }
};

// Picking.

/// Takes `path` and closes the picker. Its directory becomes the first of the recent ones.
const Picker.pick := fn(picker: *mut Picker, path: String) -> Result(void, arena.OutOfMemory) {
    buffer_set(&mut picker.picked, path)!;
    let mut last := math.min(picker.recent_count, RECENT_MAX - 1);
    for index in 0 .. picker.recent_count {
        if picker.recent[index].view() == picker.directory.view() {
            last = index;
        }
    }
    let mut first := picker.recent[last];
    buffer_set(&mut first, picker.directory.view())!;
    for step in 0 .. last {
        picker.recent[last - step] = picker.recent[last - step - 1];
    }
    picker.recent[0] = first;
    picker.recent_count = math.max(picker.recent_count, last + 1);
    picker.recent_shown = 0;
    picker.question_drop();
    picker.is_open = false;
    log.debug("a path was picked", .{});
};

/// What the mode's button does with the name field. True when that picked a path.
const Picker.submit := fn(picker: *mut Picker) -> Result(b8, arena.OutOfMemory) {
    let mode := picker.options.mode;
    if mode == .folder {
        picker.pick(picker.directory.view())!;
        return true;
    }
    let name := picker.name.view();
    if name == "" {
        picker.problem = .some(.nothing_chosen);
        return false;
    }
    // What is saved is one file in this directory. What is opened may be any path that leads to a file.
    if mode == .save {
        if let .some(fault) := name_fault(name) {
            picker.problem = .some(.name(fault));
            return false;
        }
    }
    let .some(target) := picker.resolve(name)! else {
        picker.problem = .some(.path_too_long);
        return false;
    };
    let found := look_up(target);
    if found is .directory {
        picker.name.reset();
        picker.enter(target, true)!;
        return false;
    }
    if mode == .save {
        return picker.save(target, found);
    }
    switch found {
        case .file: {
            picker.pick(target)!;
            return true;
        };
        case .refused(reason): {
            picker.problem = .some(.cannot_read(reason));
        };
        case .nothing, .other, .directory: {
            picker.problem = .some(.no_file);
        };
    }
    return false;
};

/// The first press on a name that is taken asks, and the second on the same path is the answer.
const Picker.save := fn(picker: *mut Picker, named: String, named_found: Found) -> Result(b8, arena.OutOfMemory) {
    let mut target := named;
    let mut found := named_found;
    if not picker.is_listed_name(picker.name.view()) {
        let ending := picker.extension_first();
        if picker.name.count + 1 + ending.count > NAME_BYTES_MAX {
            picker.problem = .some(.name(.too_long));
            return false;
        }
        picker.name.write('.')!;
        picker.name.write(ending)!;
        let .some(extended) := picker.resolve(picker.name.view())! else {
            picker.problem = .some(.path_too_long);
            return false;
        };
        target = extended;
        found = look_up(target);
    }
    switch found {
        case .nothing: {};
        case .directory: {
            picker.problem = .some(.is_folder);
            return false;
        };
        case .refused(reason): {
            picker.problem = .some(.cannot_read(reason));
            return false;
        };
        case .file, .other: {
            if picker.replacing.view() != target {
                buffer_set(&mut picker.replacing, target)!;
                picker.problem = .some(.exists);
                return false;
            }
        };
    }
    picker.pick(target)!;
    return true;
};

// The system's dialog.

/// What the system's dialog came to, on the thread that draws. The pick shows in the next pass.
pub const Picker.answer := fn(picker: *mut Picker, answer: SystemAnswer) {
    if picker.turn == .stale {
        picker.turn = .idle;
        return;
    }
    if picker.turn != .waiting {
        return;
    }
    switch answer {
        case .failed: {
            log.warn("the system's file dialog failed", .{});
            picker.turn = .here;
        };
        case .cancelled: {
            picker.turn = .idle;
            picker.is_open = false;
        };
        case .picked(path): {
            if picker.answer_take(path) is .error(_) {
                picker.turn = .here;
                picker.memory_failed();
            }
        };
    }
};

const Picker.answer_take := fn(picker: *mut Picker, path: String) -> Result(void, arena.OutOfMemory) {
    let name := paths.name(path);
    let is_whole := picker.options.mode != .save or picker.is_listed_name(name);
    let target := if is_whole { path } else { f"{path}.{picker.extension_first()}" };
    if target.count > PATH_BYTES_MAX {
        picker.turn = .here;
        picker.problem = .some(.path_too_long);
        return;
    }
    if is_whole or look_up(target) is .nothing {
        buffer_set(&mut picker.picked, target)!;
        picker.turn = .picked;
        return;
    }
    // The system asked about the name without its extension, and nobody about this one, so the picker does.
    picker.turn = .here;
    picker.enter(paths.directory(target), true)!;
    buffer_set(&mut picker.name, paths.name(target))!;
    buffer_set(&mut picker.replacing, target)!;
    picker.problem = .some(.exists);
};

const Picker.memory_failed := fn(picker: *mut Picker) {
    picker.problem = .some(.out_of_memory);
    context.live.failed(picker.object, "out of memory");
    log.error("the file picker ran out of memory", .{});
};

/// Asks the system's dialog when it is its turn. Whether it stands for the picker in this pass.
const Picker.system_waits := fn(picker: *mut Picker) -> b8 {
    let .some(dialog) := picker.options.system else {
        return false;
    };
    switch picker.turn {
        case .idle: {
            // Before the question, since the answer may come while it is asked.
            picker.turn = .waiting;
            if let .error(.unavailable(reason)) := dialog.ask(dialog, picker) {
                log.info("the file picker stands in for the system's dialog", .{ reason });
                picker.turn = .here;
            }
        };
        case .stale: {
            // Its dialog is still on the screen and stands for this opening too.
            picker.turn = .waiting;
        };
        case .waiting, .picked, .here: {};
    }
    return picker.turn != .here;
};

// The widget.

const Trail := struct {
    labels: String[CRUMBS_MAX] = .{};
    /// Where the path to each ends.
    ends: u64[CRUMBS_MAX] = .{};
    count: u64 = 0;
};

/// The first one falls out when there are too many.
const Trail.push := fn(trail: *mut Trail, label: String, end: u64) {
    if trail.count == CRUMBS_MAX {
        for index in 1 .. CRUMBS_MAX {
            trail.labels[index - 1] = trail.labels[index];
            trail.ends[index - 1] = trail.ends[index];
        }
        trail.count -= 1;
    }
    trail.labels[trail.count] = name_shown(label);
    trail.ends[trail.count] = end;
    trail.count += 1;
};

const trail_of := fn(path: String) -> Trail {
    let mut trail: Trail = .{};
    if text.starts_with(path, paths.SEPARATOR) {
        trail.push(ROOT_LABEL, 1);
    }
    let mut start: u64 = 0;
    for part in text.split(path, paths.SEPARATOR) {
        let end := start + part.count;
        if part != "" {
            // `C:` alone is wherever that drive stands, `C:/` its root.
            let is_drive := start == 0 and text.ends_with(part, ":");
            trail.push(part, if is_drive { math.min(end + 1, path.count) } else { end });
        }
        start = end + 1;
    }
    return trail;
};

/// The way up and the parts of the path, each of which leads to itself.
const trail_draw := fn(
    interface: *mut Interface($State, $presenter),
    picker: *mut Picker,
) -> Result(void, arena.OutOfMemory) {
    // A copy, since entering a directory writes over the path the labels point into.
    let path := picker.directory.view().copy(context.temporary)!;
    let trail := trail_of(path);
    if not interface.panel_begin("trail", .{ direction = .row, align = .center, is_frameless = true }) {
        return;
    }
    defer interface.panel_end();

    let is_root := trail.count <= 1;
    if is_root {
        interface.disabled_begin();
    }
    let goes_up := interface.button("up");
    if is_root {
        interface.disabled_end();
    }
    if goes_up {
        picker.enter("..", true)!;
    }
    // The end of a long path is where the person is. It is held until the new trail has been measured.
    if picker.trail_passes > 0 {
        interface.scroll_to_end(TRAIL);
        picker.trail_passes -= 1;
    }
    if trail.count == 0 {
        return;
    }
    interface.size_next(ui.grow(1.0));
    let mut current := trail.count - 1;
    if interface.breadcrumb(TRAIL, trail.labels[..trail.count], &mut current) {
        picker.enter(path[..trail.ends[current]], true)!;
    }
};

/// How many rows the listing has: as many as leave the rest of the dialog in the window.
const Picker.rows_fit := fn(
    picker: *mut Picker,
    interface: *mut Interface($State, $presenter),
    row_height: f32,
) -> f32 {
    if picker.rows_passes < SETTLE_PASSES {
        picker.rows_passes += 1;
        return picker.rows;
    }
    if let .some(fill) := interface.root_fill() and fill.room > 0.0 {
        let others := fill.content - picker.rows * row_height;
        let rows := math.clamp(math.floor((fill.room - others) / row_height), ROWS_MIN ..= ROWS);
        if rows != picker.rows {
            picker.rows = rows;
            picker.rows_passes = 0;
        }
    }
    return picker.rows;
};

/// The headers as buttons: a press sorts by the column, and another turns the order round.
const headers_draw := fn(interface: *mut Interface($State, $presenter), picker: *mut Picker) {
    if not interface.table_row_begin() {
        return;
    }
    defer interface.table_row_end();
    for column in meta.values(Column) {
        let is_sorted := picker.sort == *column;
        let mark: u64 = if not is_sorted { 0 } else if picker.is_descending { 2 } else { 1 };
        // Named by the column, or it would lose the focus as its mark changes.
        if interface.button(HEADER_LABELS[meta.enum_value(*column) * HEADER_MARKS + mark]) {
            picker.is_descending = is_sorted and not picker.is_descending;
            picker.sort = *column;
        }
    }
};

/// The entries. True when a press on one picked it.
const listing_draw := fn(
    interface: *mut Interface($State, $presenter),
    picker: *mut Picker,
) -> Result(b8, arena.OutOfMemory) {
    let mut pressed: ?u64 = .none;
    let mut was_named := false;
    if interface.table_begin("entries", .{ widths = &COLUMN_WIDTHS, aligns = &COLUMN_ALIGNS, is_striped = true }) {
        defer interface.table_end();
        headers_draw(interface, picker);
        interface.separator();

        let look := interface.look();
        let row_height := math.max(interface.item_height(), 1.0);
        let row_units := row_height / interface.scale();
        let rows := picker.rows_fit(interface, row_height);
        // Named by the directory, so each keeps its own place, and going back up finds it again.
        let options: ui.List = .{
            count = picker.entries.count,
            row_height = row_units,
            height = ui.fixed(row_units * rows),
        };
        if let .some(range) := interface.list_begin(picker.listed.view(), options) {
            defer interface.list_end();
            let around := interface.identity();
            defer interface.identity_set(around);
            for index in range {
                interface.identity_set(ui.id_ordinal(around, hash.fnv1a(picker.entries[index].name.bytes())));
                if not interface.table_row_begin() {
                    continue;
                }
                defer interface.table_row_end();
                let entry := &mut picker.entries[index];
                let is_named := not entry.is_directory and entry.name == picker.name.view();
                if interface.table_row_select(is_named) {
                    pressed = .some(index);
                    was_named = is_named;
                }
                if not entry.is_text_made {
                    entry.row_text_make(&mut picker.listing, &picker.place)!;
                }
                interface.label(entry.label);
                interface.label(entry.size_text, look.style.text_dim);
                interface.label(entry.modified_text, look.style.text_dim);
            }
        }
    }

    // Only now, since entering a directory writes over the entries.
    let .some(index) := pressed else {
        return false;
    };
    let entry := picker.entries[index];
    if entry.is_directory {
        if not picker.enter(entry.name, true)! {
            picker.problem = .some(.cannot_open(entry.name));
        }
        return false;
    }
    // A second press on the file that is named already is the button, as a double click is elsewhere.
    if was_named {
        return picker.submit();
    }
    picker.name_set(entry.name)!;
    return false;
};

/// A name without what would break its row or show it other than it is: control characters, and the marks that turn the
/// order of letters round, by which `exe.txt` may be `txt.exe`.
const name_shown := fn(name: String) -> String {
    let mut is_plain := true;
    for letter in name {
        is_plain = is_plain and not is_hidden_mark(letter);
    }
    if is_plain {
        return name;
    }
    let mut shown := text.Buffer.create(context.temporary);
    if shown.reserve(name.count) is .error(_) {
        return "";
    }
    for letter in name {
        if shown.write(if is_hidden_mark(letter) { '\u{FFFD}' } else { letter }) is .error(_) {
            return "";
        }
    }
    return shown.view();
};

const is_hidden_mark := fn(letter: char) -> b8 {
    let code := u32.(letter);
    let is_control := code < 0x20 or (code >= 0x7F and code < 0xA0);
    let is_turning := (code >= 0x202A and code <= 0x202E) or (code >= 0x2066 and code <= 0x2069)
        or code == 0x200E or code == 0x200F or code == 0x061C;
    return is_control or is_turning;
};

/// Under a field, which holds its name as it is: the name with the marks that nobody sees in it, where it has any.
const hidden_marks_tell := fn(interface: *mut Interface($State, $presenter), name: String) {
    let shown := name_shown(name);
    if shown != name {
        interface.label(f"hidden marks: {shown}", interface.look().style.text_dim);
    }
};

const Picker.problem_text := fn(picker: *Picker, problem: Problem) -> String {
    let name := name_shown(picker.name.view());
    return switch problem {
        case .cannot_list(reason): { f"Cannot list {name_shown(picker.listed.view())}: {reason}." };
        case .cannot_open(entry): { f"Cannot open {name_shown(entry)}." };
        case .cannot_read(reason): { f"Cannot read {name}: {reason}." };
        case .nothing_chosen: { if picker.options.mode == .open { "Pick a file." } else { "Type a name." } };
        case .name(fault): {
            switch fault {
                case .folder: { "That names a folder, not a file." };
                case .control: { "A name cannot hold a control character." };
                case .forbidden: { "A name cannot hold any of < > : \" / \\ | ? *." };
                case .ending: { "A name cannot end in a dot or a space." };
                case .device: { "That name is reserved for a device on Windows." };
                case .too_long: { "That name is too long." };
            }
        };
        case .path_too_long: { "That path is too long." };
        case .no_file: { f"There is no file {name}." };
        case .is_folder: { f"{name} is a folder." };
        case .exists: { f"{name} exists. Save again to replace it." };
        case .out_of_memory: { "Out of memory." };
    };
};

/// All below the title. True when a path was picked.
const body_draw := fn(
    interface: *mut Interface($State, $presenter),
    picker: *mut Picker,
) -> Result(b8, arena.OutOfMemory) {
    // Never wider than the window lets the dialog be, or on 80 columns it would scroll sideways as a whole.
    let width := math.min(WIDTH, interface.room().x / interface.scale());
    if not interface.panel_begin("picker", .{ width = ui.fixed(width), is_frameless = true }) {
        return false;
    }
    defer interface.panel_end();

    if picker.recent_count > 0 {
        let mut places: String[RECENT_MAX] = .{};
        for index in 0 .. picker.recent_count {
            places[index] = name_shown(picker.recent[index].view());
        }
        if interface.dropdown("recent", places[..picker.recent_count], &mut picker.recent_shown) {
            picker.enter(picker.recent[picker.recent_shown].view(), true)!;
        }
    }
    trail_draw(interface, picker)!;
    // Typing leads there as soon as it names a directory, and the field is left to the person.
    if interface.text_input("path", &mut picker.field, .{ bytes_max = PATH_BYTES_MAX }) {
        picker.enter(picker.field.view(), false)!;
    }
    hidden_marks_tell(interface, picker.field.view());
    let mut is_picked := listing_draw(interface, picker)!;

    let dim := interface.look().style.text_dim;
    if picker.entries.count == 0 {
        let is_filtered := picker.options.extensions.count > 0;
        interface.label(if is_filtered { "no matching files here" } else { "nothing here" }, dim);
    }
    if picker.left_out > 0 {
        interface.label(f"{picker.left_out} more entries not shown", dim);
    }
    if let .some(problem) := picker.problem {
        interface.label(picker.problem_text(problem));
    }
    interface.toggle("hidden files", &mut picker.shows_hidden);
    if picker.options.mode != .folder {
        if interface.text_input("name", &mut picker.name, .{ bytes_max = PATH_BYTES_MAX }) {
            picker.question_drop();
        }
        hidden_marks_tell(interface, picker.name.view());
    }
    if interface.panel_begin("actions", .{ direction = .row, children = ui.grow(1.0), is_frameless = true }) {
        defer interface.panel_end();
        if interface.button("cancel") {
            picker.is_open = false;
        }
        let action := switch picker.options.mode {
            case .open: { "open" };
            case .save: { "save" };
            case .folder: { "choose" };
        };
        if interface.button(action) {
            is_picked = picker.submit()!;
        }
    }
    return is_picked;
};

const Picker.show := fn(
    picker: *mut Picker,
    interface: *mut Interface($State, $presenter),
    id: String,
    site: meta.Location,
) -> Result(b8, arena.OutOfMemory) {
    if not picker.is_listed or picker.directory.view() != picker.listed.view() {
        picker.start()!;
    } else if picker.is_stale() {
        picker.list()!;
    }
    if picker.sort != picker.listed_sort or picker.is_descending != picker.listed_descending {
        picker.sort_entries();
    }
    let title := if picker.options.title != "" {
        picker.options.title
    } else {
        switch picker.options.mode {
            case .open: { "Open file" };
            case .save: { "Save file" };
            case .folder: { "Choose folder" };
        }
    };
    if not interface.dialog_begin(id, .{ title }, &mut picker.is_open, site) {
        return false;
    }
    defer interface.dialog_end();
    return body_draw(interface, picker);
};

/// The dialog while `picker.is_open`. It gives the path in the pass in which one is picked and closes; the path stands
/// until the next pick.
///
/// A press on a directory enters it. A press on a file names it, and another one, or the button, picks it. Saving over a
/// file asks first, and the second press replaces it.
@trace("ui.file_picker")
pub const Interface.file_picker := fn(
    interface: *mut Interface($State, $presenter),
    id: String,
    picker: *mut Picker,
    site: meta.Location = meta.caller(),
) -> ?String {
    if not picker.is_open {
        // The next opening asks the system again. A dialog still up from this one answers to nobody until then.
        picker.turn = if picker.turn == .waiting or picker.turn == .stale { .stale } else { .idle };
        // The disk goes on meanwhile: it is read anew, and no question about it is half answered.
        picker.is_listed = false;
        picker.question_drop();
        return .none;
    }
    if picker.system_waits() {
        if picker.turn != .picked {
            return .none;
        }
        picker.turn = .idle;
        picker.is_open = false;
        return .some(picker.picked.view());
    }
    let .value(is_picked) := picker.show(interface, id, site) else {
        picker.memory_failed();
        return .none;
    };
    return if is_picked { .some(picker.picked.view()) } else { .none };
};
