//! What a program keeps from one run to the next, in files of its own under the user's data directory:
//! `save.write("slots/1.ns", &game)!` and `save.read(Game, "slots/1.ns", memory)!`. The type is the format: its fields are
//! what is written, `#serde.Document` its version and `#serde.Since` what a field added later is worth in an older file.
//!
//! A write replaces the file in one step, so a crash or a power cut leaves the old save or the new one. The binary form
//! is checked as it is read; `.format = .text` is for a file a person may open, and an edit does not break it: `mend`
//! reads one past what is wrong in it. A `#secret` value is written as it is, for a save is read back, so a file that
//! holds one asks for `is_private`. No save is opaque: `nya query data <file>` prints one, and `serde.differences` says
//! what two hold differently.
//!
//! Faults a simulation injects, all through `context.files`: a disk that is full or refuses, a directory that cannot be
//! made, a file cut short or with a bit turned.
scope save;

const arena := scope "std/arena";
const convert := scope "std/convert";
const event := scope "engine/event";
const file := scope "std/file";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const path := scope "std/path";
const serde := scope "std/serde";
const text := scope "std/text";

pub const Format := enum u8 {
    /// Small and fast, with a checksum.
    binary;
    /// The same value as text, for a person to read and change.
    text;
};

pub const Options := struct {
    format: Format = .binary;
    /// Only this user may read a new file.
    is_private: b8 = false;
};

/// Its texts stand in the memory `read` was given, and in `context.temporary` for every other call, until the frame ends.
pub const Error := union {
    /// The program has no directory it may write to; `start` logged why.
    no_directory;
    /// Empty, absolute, or leading out of the save directory.
    path_refused: String;
    /// Nothing is saved there, which a first run always finds.
    not_found;
    file: file.Error;
    /// The file is there and does not hold the type.
    content: serde.Error;
    out_of_memory;
};

const SAVES_WRITTEN: u64 = 0;
const SAVES_WRITTEN_BYTES: u64 = 1;
const SAVES_WRITTEN_AT: u64 = 2;
const SAVES_READ: u64 = 3;
const SAVES_READ_BYTES: u64 = 4;
const SAVES_READ_AT: u64 = 5;
const SAVES: live.Kind = .{
    name = "saves",
    numbers = .{
        .{ name = "written" },
        .{ name = "bytes of the last written", unit = .bytes },
        // By the program's own clock, `context.clock.elapsed()`.
        .{ name = "last written at", unit = .nanoseconds },
        .{ name = "read" },
        .{ name = "bytes of the last read", unit = .bytes },
        .{ name = "last read at", unit = .nanoseconds },
    },
    states = .{ "ready", "nowhere to write" },
};
const SAVES_READY: u64 = 0;
const SAVES_NOWHERE: u64 = 1;

/// `context.saves`: where the saves are. `context.live` lists it, with the reason of the last call that failed.
#context.Field.{ name = "saves" }
pub const Saves := struct {
    /// `.none` before `start` and where there is nowhere to write.
    directory: ?String = .none;
    object: live.Object = .{};
};

/// Finds and makes the directory of `application`, its reverse domain name. A program without one still runs; every call
/// then answers `no_directory`. `app.begin` calls it.
pub const start := fn(application: String, site: meta.Location = meta.caller()) {
    let saves := &mut context.saves;
    // A rerun of `main` finds it open.
    if saves.object == live.Object.{} {
        saves.object = context.live.open(&SAVES, "saves", site);
    }
    context.live.state_set(saves.object, SAVES_NOWHERE);
    let .value(root) := context.environment.user_directory(.data, application, context.allocator) else {
        context.live.failed(saves.object, "the user has no data directory");
        log.warn("nothing can be saved: the user has no data directory", .{ application });
        return;
    };
    if let .error(refusal) := file.Directory.create(root, .{ is_private = true }) {
        context.live.failed(saves.object, refusal.reason());
        log.warn(
            "nothing can be saved: the directory cannot be made",
            .{ directory = root, reason = refusal.reason() },
        );
        return;
    }
    saves.directory = .some(root);
    context.live.state_set(saves.object, SAVES_READY);
    log.info("saves", .{ directory = root });
};

/// `app.end` calls it.
pub const stop := fn() {
    context.live.close(context.saves.object);
    context.saves = .{};
};

const now_nanoseconds := fn() -> u64 {
    return convert.saturate(u64, context.clock.elapsed().count);
};

/// Notes and logs why a call failed. A file that is not there is an answer, and why there is no directory `start` said.
const noted := fn(result: Result($T, Error), operation: String, relative: String) -> Result(T, Error) {
    if let .error(refusal) := &result and not (refusal is .not_found) and not (refusal is .no_directory) {
        context.live.failed(context.saves.object, f"{operation} {relative}: {*refusal}");
        log.error("a save failed", .{ operation, path = relative, refusal = *refusal });
    }
    return result;
};

pub const directory := fn() -> ?String {
    return context.saves.directory;
};

/// Where `relative` is on disk, for a database or another library's file. Either slash separates, so that a save made on
/// one system is found on every other.
pub const path_of := fn(relative: String, memory: *mut arena.Arena) -> Result(String, Error) {
    return noted(place_of(relative, memory), "find a path for", relative);
};

const place_of := fn(relative: String, memory: *mut arena.Arena) -> Result(String, Error) {
    let root := context.saves.directory.or_error(.no_directory)!;
    if not is_inside(relative) {
        return .error(.path_refused(relative));
    }
    let slashed := text.replace(memory, relative, "\\", "/")!;
    return .value(path.join(memory, root, slashed)!);
};

/// A name with `..` in it is a name; `..` alone between two slashes is a way out. A colon names a drive or a hidden part
/// of a file on Windows.
const is_inside := fn(relative: String) -> b8 {
    if relative.count == 0 or path.is_absolute(relative) {
        return false;
    }
    let bytes := relative.bytes();
    let mut start_at: u64 = 0;
    for at in 0 ..= bytes.count {
        if at < bytes.count and bytes[at] != '/' and bytes[at] != '\\' {
            continue;
        }
        let part := relative[start_at .. at];
        // An empty first part is a leading slash, absolute on the other system if not on this one, and an empty last one
        // names a directory.
        if part.count == 0 and (at == 0 or at == bytes.count) {
            return false;
        }
        if part.count > 0 and not is_file_name(part) {
            return false;
        }
        start_at = at + 1;
    }
    return true;
};

/// Whether `name` names a file or a directory on every system, since saves travel between them: nothing Windows reserves,
/// no control character, no dot or space at the end, so `..` neither.
pub const is_file_name := fn(name: String) -> b8 {
    for byte in name.bytes() {
        if *byte < ' ' or *byte in "<>:\"/\\|?*".bytes() {
            return false;
        }
    }
    if name.count == 0 or text.ends_with(name, ".") or text.ends_with(name, " ") {
        return false;
    }
    // Windows opens the device whatever the ending, and whatever spaces stand before it: `nul .save` is no file.
    let stem := text.trim(if let .some(dot) := text.find(name, ".") { name[..dot] } else { name });
    for device in DEVICES {
        if text.equal_ignore_ascii_case(stem, *device) {
            return false;
        }
    }
    return true;
};

/// Windows takes a raised 1, 2 or 3 for the digit.
const DEVICES: String[30] = .{
    "con",
    "conin$",
    "conout$",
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
    "com¹",
    "com²",
    "com³",
    "lpt1",
    "lpt2",
    "lpt3",
    "lpt4",
    "lpt5",
    "lpt6",
    "lpt7",
    "lpt8",
    "lpt9",
    "lpt¹",
    "lpt²",
    "lpt³",
};

/// Makes the directories above it too. Once the file is whole, `.save_written` tells of it.
pub const write := fn(relative: String, value: *$T, options: Options = .{}) -> Result(void, Error) {
    noted(value_write(relative, value, options), "write", relative)!;
    written_tell(relative);
};

/// As `write`, of what the program has made itself.
pub const write_bytes := fn(relative: String, bytes: Slice(*u8), is_private: b8 = false) -> Result(void, Error) {
    noted(bytes_write(relative, bytes, is_private), "write", relative)!;
    written_tell(relative);
};

const written_tell := fn(relative: String) {
    if event.send(.save_written(relative)) is .error(_) {
        log.debug("nobody hears of the save", .{ path = relative });
    }
};

const value_write := fn(relative: String, value: *$T, options: Options) -> Result(void, Error) {
    @trace("save.write") {
        let memory := context.temporary;
        let mark := memory.scope_begin();
        defer(.success) memory.scope_end(mark);
        return switch options.format {
            case .binary: { binary_write(relative, value, options, memory) };
            case .text: { text_write(relative, value, options, memory) };
        };
    }
};

const binary_write := fn(
    relative: String,
    value: *$T,
    options: Options,
    memory: *mut arena.Arena,
) -> Result(void, Error) {
    let mut bytes := u8[].create(memory);
    serde.ns_write_binary(&mut bytes, value, .{}, .write).map_error(fn(refusal) Error.content(refusal))!;
    return bytes_write(relative, bytes.items, options.is_private);
};

/// The words go to the file from the buffer that holds them, with no copy of them in between.
const text_write := fn(
    relative: String,
    value: *$T,
    options: Options,
    memory: *mut arena.Arena,
) -> Result(void, Error) {
    let mut words := text.Buffer.create(memory);
    // A person's edit would never match one.
    serde.ns_write(&mut words, value, .{ checksum = false }, .write).map_error(fn(refusal) Error.content(refusal))!;
    return bytes_write(relative, words.view().bytes(), options.is_private);
};

const bytes_write := fn(relative: String, bytes: Slice(*u8), is_private: b8) -> Result(void, Error) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer(.success) memory.scope_end(mark);
    let place := place_of(relative, memory)!;
    file.Directory.create(path.directory(place), .{ is_private = true }).map_error(fn(refusal) Error.file(refusal))!;
    file.write(place, bytes, .{ is_private }).map_error(fn(refusal) Error.file(refusal))!;
    let object := context.saves.object;
    context.live.add(object, SAVES_WRITTEN);
    context.live.set(object, SAVES_WRITTEN_BYTES, bytes.count);
    context.live.set(object, SAVES_WRITTEN_AT, now_nanoseconds());
    log.debug("saved", .{ path = relative, bytes = bytes.count });
};

/// Everything in the value stands in `memory`. A file of an older version is read as `#serde.Since` says; for one the type
/// no longer describes, `version` says which old type to read it as. A name that an enum or a union no longer has costs the
/// entry or the field it stands in and not the save. The log lists the first `serde.FINDINGS_MAX` and counts the rest.
pub const read := fn(T: type, relative: String, memory: *mut arena.Arena) -> Result(T, Error) {
    return noted(value_read(T, relative, memory), "read", relative);
};

const value_read := fn(T: type, relative: String, memory: *mut arena.Arena) -> Result(T, Error) {
    @trace("save.read") {
        let scratch := arena.scratch(memory);
        let mark := scratch.scope_begin();
        defer scratch.scope_end(mark);
        // An error names the path when the scratch memory is gone.
        let bytes := bytes_read(place_of(relative, memory)!, scratch)!;
        let mut lost := serde.Error[].create(memory);
        let mut lost_more: u64 = 0;
        let options: serde.NsOptions = .{ skipped = .some(&mut lost), skipped_more = .some(&mut lost_more) };
        let value := serde.ns_parse(T, bytes, memory, relative, options).map_error(fn(refusal) Error.content(refusal))!;
        for refusal in lost.items {
            log.warn("a part of a save is left out: the program no longer knows it", .{ path = relative, refusal });
        }
        if lost_more > 0 {
            log.warn("a save has more such parts", .{ path = relative, count = lost_more });
        }
        read_note(bytes.count);
        return value;
    }
};

const read_note := fn(bytes: u64) {
    let object := context.saves.object;
    context.live.add(object, SAVES_READ);
    context.live.set(object, SAVES_READ_BYTES, bytes);
    context.live.set(object, SAVES_READ_AT, now_nanoseconds());
};

/// The file as it stands, for a program that reads and writes its text itself.
pub const read_bytes := fn(relative: String, memory: *mut arena.Arena) -> Result(Slice(*u8), Error) {
    return noted(whole_read(relative, memory), "read", relative);
};

const whole_read := fn(relative: String, memory: *mut arena.Arena) -> Result(Slice(*u8), Error) {
    let bytes := bytes_read(place_of(relative, memory)!, memory)!;
    read_note(bytes.count);
    return .value(bytes);
};

const bytes_read := fn(place: String, memory: *mut arena.Arena) -> Result(Slice(*u8), Error) {
    return switch file.read_all(place, memory) {
        case .value(bytes): { .value(bytes) };
        case .error(.not_found(_)): { .error(.not_found) };
        case .error(refusal): { .error(.file(refusal)) };
    };
};

/// The `#serde.Document.version` it was written with.
pub const version := fn(relative: String) -> Result(u32, Error) {
    return noted(version_read(relative), "read the version of", relative);
};

const version_read := fn(relative: String) -> Result(u32, Error) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer(.success) memory.scope_end(mark);
    let bytes := bytes_read(place_of(relative, memory)!, memory)!;
    return serde.ns_version(bytes).map_error(fn(refusal) Error.content(refusal));
};

/// False too where it cannot be told, which the log says.
pub const exists := fn(relative: String) -> b8 {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    return noted(is_there(relative, memory), "ask after", relative).or(false);
};

const is_there := fn(relative: String, memory: *mut arena.Arena) -> Result(b8, Error) {
    let place := place_of(relative, memory)!;
    return file.exists(place).map_error(fn(refusal) Error.file(refusal));
};

/// One that is not there is no error.
pub const remove := fn(relative: String) -> Result(void, Error) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer(.success) memory.scope_end(mark);
    let result := noted(file_remove(relative, memory), "remove", relative);
    if result is .value {
        log.debug("a save is gone", .{ path = relative });
    }
    return result;
};

const file_remove := fn(relative: String, memory: *mut arena.Arena) -> Result(void, Error) {
    let place := place_of(relative, memory)!;
    return switch file.remove(place) {
        case .value, .error(.not_found(_)): { .value };
        case .error(refusal): { .error(.file(refusal)) };
    };
};

/// Puts a file out of the way, over whatever stood there, as one that cannot be read and may still be worth mending.
pub const rename := fn(relative: String, new: String) -> Result(void, Error) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer(.success) memory.scope_end(mark);
    return noted(file_rename(relative, new, memory), "rename", relative);
};

const file_rename := fn(relative: String, new: String, memory: *mut arena.Arena) -> Result(void, Error) {
    return file.rename(place_of(relative, memory)!, place_of(new, memory)!).map_error(fn(refusal) Error.file(refusal));
};

/// Over whatever stood at `new`, in one step.
pub const copy := fn(relative: String, new: String) -> Result(void, Error) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer(.success) memory.scope_end(mark);
    return noted(file_copy(relative, new, memory), "copy", relative);
};

const file_copy := fn(relative: String, new: String, memory: *mut arena.Arena) -> Result(void, Error) {
    return file.copy(place_of(relative, memory)!, place_of(new, memory)!).map_error(fn(refusal) Error.file(refusal));
};
