//! Saves as a player sees them: named slots with a date, a play time and a place, listed newest first without reading a
//! whole world, and a rotation of autosaves. The game's state is one struct of the program, and each field of it is a
//! part read by itself, so a part an update broke or a disk damaged costs that part and no other.
//!
//! A damaged save is refused and never traps later. What a type's clause says is tested as it is read, and after that
//! `read` calls the `verify` of every value in a part whose type attaches one, `fn(value: *Self) -> Result(void, E)`. A
//! name that an enum has no longer, a status or an item, costs that one entry and is told in `Read.skipped`.
//!
//! A save of an older game is met before it is read, since its parts may need the older types:
//!
//! ```nya
//! if slots.meta_of("slot_1", memory)!.game_version < 3 {
//!     let mut before: GameBefore3 = .{};
//!     _ = slots.read("slot_1", &mut before, memory)!;
//!     game = before.brought_up();
//! }
//! ```
//!
//! ```nya
//! const Game := struct {
//!     monsters: world.Scene(Monster);
//!     #save_slot.Optional
//!     quests: Quests = .{};
//! };
//! let slots: save_slot.Slots = .{ directory };
//! slots.write("slot_1", &game, .{ place = "the basin", playtime })!;
//! let read := slots.read("slot_1", &mut game, memory)!;
//! ```
scope save_slot;

const arena := scope "std/arena";
const .{ file, hash, list, log, map, math, meta, path, serde, slice, text, time } := scope "std";
const saves := scope "engine/save";

pub const NAME_BYTES_MAX: u64 = 47;
pub const AUTOSAVES_MAX: u32 = 16;
pub const AUTOSAVE_PREFIX: String = "auto_";
/// The highest number `name_next` tries.
pub const NUMBER_MAX: u32 = 999;
/// How many skipped names of one save are logged one by one. `Read.skipped` has the others.
const SKIPPED_LOGGED_MAX: u64 = 8;

/// The whole slot, which is there when this file is. Its meta stands in it too, so one without its sidecar is still
/// listed and loads.
///
/// One part follows another, a line `part <name> <bytes> <checksum>` and then the document of so many bytes. No line of
/// a document starts like that, since its texts write a line break as `\n`, so each part is found without the ones
/// before it, whatever is wrong with those.
const GAME_SUFFIX: String = ".save";
/// The meta alone, so that a list does not read whole worlds. It is never older than the game's file.
const META_SUFFIX: String = ".meta.ns";

/// For people, `read` does not ask for it.
const FIRST_LINE: String = "A saved game, one part after another.\n";
const PART: String = "\npart ";
/// The part of the meta, a name no field has.
const META_PART: String = ".meta";

/// A field of the game a save may lack or hold wrongly: it keeps what it has and the load goes on. Every other field is
/// required.
pub const Optional := struct {};

pub const Kind := enum {
    manual;
    /// Written by `autosave`.
    auto;
    quick;
};

/// What a load screen shows.
pub const Meta := struct {
    kind: Kind = .manual;
    /// Set by `write`.
    written_at: time.Instant = time.EPOCH;
    playtime: time.Duration = .{};
    /// Where the player stood, in the game's words.
    place: String = "";
    /// The game's own number for what its saves look like.
    game_version: u32 = 0;
    /// Set by `autosave`, one more than that of the last one, since the clock may be set back.
    autosave_number: u64 = 0;
};

pub const Listed := struct {
    name: String;
    meta: Meta;
};

pub const Corrupt := struct {
    /// The field of the game, empty where the file as a whole cannot be read.
    part: String = "";
    cause: union {
        missing;
        /// Its bytes are not the ones that were written.
        damaged;
        unreadable: serde.Error;
        /// What the `verify` of a value in it said, after the name of the value's type.
        refused: String;
    };
};

/// The slots in one directory, the program's save folder.
pub const Slots := struct {
    directory: String;
};

/// Whether `name` may name a slot: a file name on every system, `save.is_file_name`, with no `..` in it.
pub const is_name := fn(name: String) -> b8 {
    return name.count <= NAME_BYTES_MAX and not text.contains(name, "..") and saves.is_file_name(name);
};

const Slots.path := fn(
    slots: Slots,
    name: String,
    suffix: String,
    memory: *mut arena.Arena,
) -> Result(String, arena.OutOfMemory) {
    return path.join(memory, slots.directory, f"{name}{suffix}");
};

/// Writes `game` into the slot `name`, in place of what was there. A crash at any moment leaves the old save or the new
/// one.
@trace("save_slot.write")
pub const Slots.write := fn(
    slots: Slots,
    name: String,
    game: *$Game,
    meta_given: Meta = .{},
) -> Result(
    void,
    union { invalid_name; not_found: file.NotFound; failed: file.Failure; unwritable: serde.Error; out_of_memory; },
) {
    if not is_name(name) {
        return .error(.invalid_name);
    }
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut stamped := meta_given;
    stamped.written_at = context.clock.now();

    let mut whole := text.Buffer.create(memory);
    whole.write(FIRST_LINE)!;
    part_write(&mut whole, META_PART, stamped, memory)!;
    unroll for field in meta.fields(Game) {
        part_write(&mut whole, field.name, meta.field_get(*game, field), memory)!;
    }
    let sidecar := document_write(stamped, .{}, memory)!;
    file.Directory.create(slots.directory, .{ is_private = true })!;
    let sidecar_path := slots.path(name, META_SUFFIX, memory)!;
    // The old sidecar goes first, so a crash at any of the three leaves none that is older than its game: without one
    // the meta comes from the game's file.
    if let .error(.failed(failure)) := file.remove(sidecar_path) {
        return .error(.failed(failure));
    }
    file.write(slots.path(name, GAME_SUFFIX, memory)!, whole.view(), .{ is_private = true })!;
    // The game is saved by now, with the meta in it.
    if let .error(failure) := file.write(sidecar_path, sidecar, .{ is_private = true }) {
        log.warn("a save is written without its sidecar", .{ slot = name, failure });
    }
    log.info("saved", .{ slot = name, kind = stamped.kind, place = stamped.place });
};

const part_write := fn(
    whole: *mut text.Buffer,
    name: String,
    value: $T,
    memory: *mut arena.Arena,
) -> Result(void, union { unwritable: serde.Error; out_of_memory; }) {
    let document := document_write(value, .{ checksum = false }, memory)!;
    whole.write(f"{PART}{name} {document.count} {checksum_of(name, document.bytes())}\n")!;
    whole.write(document)!;
};

/// Over the name too, so a part whose name was damaged into another's is not taken for it.
const checksum_of := fn(name: String, document: Slice(*u8)) -> String {
    return f"{hash.wyhash(document, hash.wyhash(name.bytes())):0>16x}";
};

const document_write := fn(
    value: $T,
    options: serde.NsOptions,
    memory: *mut arena.Arena,
) -> Result(String, union { unwritable: serde.Error; }) {
    let mut written := text.Buffer.create(memory);
    if let .error(cause) := serde.ns_write(&mut written, value, options, .write) {
        return .error(.unwritable(cause));
    }
    return .value(written.view());
};

pub const Read := struct {
    /// All defaults where it was damaged and its sidecar is gone too, which is logged.
    meta: Meta;
    /// How many optional parts were not in the save or not readable, and stayed as they were. Each is logged.
    kept: u32 = 0;
    /// The names that their enum or union has no longer, up to `serde.FINDINGS_MAX` of each part. The entry one stood
    /// in is left out, a field has its default.
    skipped: Slice(*serde.Error) = .{};
    /// How many more there were.
    skipped_more: u64 = 0;
};

/// Reads the slot into `game`, its strings and slices into `memory`. An error leaves `game` as it was.
@trace("save_slot.read")
pub const Slots.read := fn(
    slots: Slots,
    name: String,
    game: *mut $Game,
    memory: *mut arena.Arena,
) -> Result(
    Read,
    union { invalid_name; not_found: file.NotFound; failed: file.Failure; corrupt: Corrupt; out_of_memory; },
) {
    let mut skipped: Skipped = .{ names = .create(memory) };
    let whole := slots.game_read(name, memory)!;
    let mut filled := *game;
    let mut read: Read = .{ meta = .{} };
    switch slots.meta_in(whole, name, memory) {
        case .value(found) { read.meta = found; }
        case .error(.corrupt(corrupt)) {
            log.warn("a save has lost its meta, the game in it is read", .{ slot = name, cause = corrupt.cause });
        }
        case .error(.out_of_memory) { return .error(.out_of_memory); }
    }
    unroll for field in meta.fields(Game) {
        let part := part_read(field.type, whole, field.name, &mut skipped, memory);
        switch part {
            case .value(value) { meta.field_set(&mut filled, field, value); }
            case .error(.corrupt(corrupt)) {
                if meta.tag_find(field, Optional) is .none {
                    return .error(.corrupt(corrupt));
                }
                log.warn(
                    "a part of a save was not read, this run's is kept",
                    .{ slot = name, part = field.name, cause = corrupt.cause },
                );
                read.kept += 1;
            }
            case .error(.out_of_memory) { return .error(.out_of_memory); }
        }
    }
    skipped_log(name, &skipped);
    *game = filled;
    read.skipped = skipped.names.items;
    read.skipped_more = skipped.more;
    return .value(read);
};

/// What the parts read so far have skipped.
const Skipped := struct {
    names: list.DynamicArray(serde.Error);
    /// Those that no list had room for.
    more: u64 = 0;
};

const skipped_log := fn(name: String, skipped: *Skipped) {
    let names := skipped.names.items;
    let logged := math.min(names.count, SKIPPED_LOGGED_MAX);
    for position in 0 .. logged {
        log.warn(
            "a save has a name this game has not, its entry is left out",
            .{ slot = name, skipped = names[position] },
        );
    }
    let rest := names.count - logged + skipped.more;
    if rest > 0 {
        log.warn("a save has more such names", .{ slot = name, count = rest });
    }
};

const Slots.game_read := fn(
    slots: Slots,
    name: String,
    memory: *mut arena.Arena,
) -> Result(Slice(*u8), union { invalid_name; not_found: file.NotFound; failed: file.Failure; out_of_memory; }) {
    if not is_name(name) {
        return .error(.invalid_name);
    }
    return .value(file.read_all(slots.path(name, GAME_SUFFIX, memory)!, memory)!);
};

/// The document of the part `name`, if it is the one that was written.
const part_find := fn(whole: Slice(*u8), name: String) -> Result(Slice(*u8), union { missing; damaged; }) {
    let head := f"{PART}{name} ";
    let start := text.find(whole, head.bytes()).or_error(.missing)! + head.count;
    let rest := whole[start..];
    let line_bytes := text.find(rest, "\n".bytes()).or_error(.damaged)!;
    let .value(line) := text.from_utf8(rest[..line_bytes]) else {
        return .error(.damaged);
    };
    let (count_text, checksum) := text.cut(line, " ").or_error(.damaged)!;
    let body := rest[line_bytes + 1 .. rest.count];
    let .value(count) := u64.parse(count_text) else {
        return .error(.damaged);
    };
    if count > body.count or checksum_of(name, body[..count]) != checksum {
        return .error(.damaged);
    }
    return .value(body[..count]);
};

/// Every part has a list of its own for what it skips, so that no part uses up another's `serde.FINDINGS_MAX`, and what
/// a part that is not taken has skipped is told of nowhere.
const part_read := fn(
    T: type,
    whole: Slice(*u8),
    name: String,
    skipped: *mut Skipped,
    memory: *mut arena.Arena,
) -> Result(T, union { corrupt: Corrupt; out_of_memory; }) {
    let document := switch part_find(whole, name) {
        case .value(found) { found }
        case .error(.missing) { return .error(.corrupt(.{ part = name, cause = .missing })); }
        case .error(.damaged) { return .error(.corrupt(.{ part = name, cause = .damaged })); }
    };
    let mut own := list.DynamicArray(serde.Error).create(memory);
    let mut own_more: u64 = 0;
    let options: serde.NsOptions = .{ skipped = .some(&mut own), skipped_more = .some(&mut own_more) };
    let mut value := switch serde.ns_parse(T, document, memory, name, options) {
        case .value(read) { read }
        case .error(cause) { return .error(.corrupt(.{ part = name, cause = .unreadable(cause) })); }
    };
    if let .some(flaw) := flaw_in(&mut value) {
        let why := flaw.copy(memory).or("no memory is left to say why");
        return .error(.corrupt(.{ part = name, cause = .refused(why) }));
    }
    skipped.names.append(own.items)!;
    skipped.more += own_more;
    return .value(value);
};

/// Asks every value in `held` whose type attaches a `verify`, and says what the first one refused has wrong.
const flaw_in := fn(held: *mut $T) -> ?String
limit depth 2 * serde.DEPTH_MAX
{
    if meta.is_attached(T, "verify") {
        if let .error(flaw) := held.verify() {
            return .some(f"{meta.type_info(T).name}: {flaw:?}");
        }
    }
    // Containers first, since what lies past their count is no value.
    let generic := meta.generic(T);
    if generic == Slice {
        return flaw_in_each(*held);
    } else if generic == list.DynamicArray {
        return flaw_in_each(held.items);
    } else if generic == list.Fixed {
        return flaw_in_each(held.view());
    } else if generic == map.Map {
        for (key, inner) in &mut *held {
            let mut key_held := *key;
            if let .some(flaw) := flaw_in(&mut key_held) {
                return .some(flaw);
            }
            if let .some(flaw) := flaw_in(inner) {
                return .some(flaw);
            }
        }
        return .none;
    }
    switch meta.kind(T) {
        case .struct, .tuple {
            unroll for field in meta.fields(T) {
                if let .some(flaw) := flaw_in(meta.field_pointer(held, field)) {
                    return .some(flaw);
                }
            }
        }
        case .union {
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    if let .some(payload) := meta.variant_get(held, variant) {
                        let mut inner := *payload;
                        return flaw_in(&mut inner);
                    }
                }
            }
        }
        case .pointer {
            let mut inner := **held;
            return flaw_in(&mut inner);
        }
        case .array {
            for index in 0 .. T.count {
                if let .some(flaw) := flaw_in(&mut (*held)[index]) {
                    return .some(flaw);
                }
            }
        }
        case _ {}
    }
    return .none;
};

const flaw_in_each := fn(values: Slice(*$T)) -> ?String
limit depth 2 * serde.DEPTH_MAX
{
    // Numbers attach nothing, and a document may hold millions of them.
    let is_number := switch meta.kind(T) {
        case .integer, .float, .boolean, .vector { true }
        case _ { false }
    };
    if is_number {
        return .none;
    }
    for held in values {
        let mut inner := *held;
        if let .some(flaw) := flaw_in(&mut inner) {
            return .some(flaw);
        }
    }
    return .none;
};

/// What a slot says of itself, before the game in it is read: which `game_version` wrote it, so that `read` can be
/// given the types of that version.
pub const Slots.meta_of := fn(
    slots: Slots,
    name: String,
    memory: *mut arena.Arena,
) -> Result(
    Meta,
    union { invalid_name; not_found: file.NotFound; failed: file.Failure; corrupt: Corrupt; out_of_memory; },
) {
    let whole := slots.game_read(name, memory)!;
    return .value(slots.meta_in(whole, name, memory)!);
};

/// Out of the game's file, or out of the sidecar where it is damaged there.
const Slots.meta_in := fn(
    slots: Slots,
    whole: Slice(*u8),
    name: String,
    memory: *mut arena.Arena,
) -> Result(Meta, union { corrupt: Corrupt; out_of_memory; }) {
    let mut skipped: Skipped = .{ names = .create(memory) };
    return switch part_read(Meta, whole, META_PART, &mut skipped, memory) {
        case .value(read) { .value(read) }
        case .error(failure) {
            if let .some(read) := slots.sidecar_read(name, memory)! { .value(read) } else { .error(failure) }
        }
    };
};

/// `.none` where there is no good one.
const Slots.sidecar_read := fn(
    slots: Slots,
    name: String,
    memory: *mut arena.Arena,
) -> Result(?Meta, arena.OutOfMemory) {
    if let .value(bytes) := file.read_all(slots.path(name, META_SUFFIX, memory)!, memory)
        and let .value(read) := serde.ns_parse(Meta, bytes, memory, name)
        {
            return .value(.some(read));
        }
    return .value(.none);
};

/// The same for a list, out of the sidecar where there is a good one.
const Slots.meta_read := fn(
    slots: Slots,
    name: String,
    memory: *mut arena.Arena,
) -> Result(
    Meta,
    union { invalid_name; not_found: file.NotFound; failed: file.Failure; corrupt: Corrupt; out_of_memory; },
) {
    if let .some(read) := slots.sidecar_read(name, memory)! {
        return .value(read);
    }
    return slots.meta_of(name, memory);
};

/// Every slot, newest first and then by name. One whose meta cannot be read is left out and logged; a directory that is
/// not there yet has none.
@trace("save_slot.list")
pub const Slots.list := fn(
    slots: Slots,
    memory: *mut arena.Arena,
) -> Result(Slice(*Listed), union { failed: file.Failure; out_of_memory; }) {
    let directory := switch file.Directory.open(slots.directory, memory) {
        case .value(opened) { opened }
        case .error(.not_found(_)) { return .value(.{}); }
        case .error(.failed(failure)) { return .error(.failed(failure)); }
    };
    let found := memory.push_slice(Listed, directory.names.count)!;
    let mut count: u64 = 0;
    for entry in directory.entries() {
        let .value(file_name) := entry else {
            continue;
        };
        if not text.ends_with(file_name, GAME_SUFFIX) {
            continue;
        }
        let name := file_name[..file_name.count - GAME_SUFFIX.count];
        // One that somebody put there under a name no `write` takes is no slot.
        if not is_name(name) {
            continue;
        }
        switch slots.meta_read(name, memory) {
            case .value(read) {
                found[count] = .{ name, meta = read };
                count += 1;
            }
            case .error(failure) { log.warn(
                "a save slot is left out, its meta cannot be read",
                .{ slot = name, failure },
            ); }
        }
    }
    slice.sort_by(found[..count], is_before);
    return .value(found[..count]);
};

const is_before := fn(left: *Listed, right: *Listed) -> b8 {
    if left.meta.written_at != right.meta.written_at {
        return left.meta.written_at > right.meta.written_at;
    }
    return left.name < right.name;
};

pub const Slots.exists := fn(
    slots: Slots,
    name: String,
) -> Result(b8, union { not_found: file.NotFound; failed: file.Failure; out_of_memory; }) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    return .value(is_name(name) and file.exists(slots.path(name, GAME_SUFFIX, context.temporary)!)!);
};

/// `prefix` and the lowest number from 1 that no slot has yet.
pub const Slots.name_next := fn(
    slots: Slots,
    prefix: String,
    memory: *mut arena.Arena,
) -> Result(String, union { invalid_name; all_taken; not_found: file.NotFound; failed: file.Failure; out_of_memory; }) {
    for number in 1 ..= NUMBER_MAX {
        let name := f"{prefix}{number}";
        if not is_name(name) {
            return .error(.invalid_name);
        }
        if not slots.exists(name)! {
            return .value(name.copy(memory)!);
        }
    }
    return .error(.all_taken);
};

/// Deletes a slot. One that is not there is fine.
pub const Slots.delete := fn(
    slots: Slots,
    name: String,
) -> Result(void, union { invalid_name; failed: file.Failure; out_of_memory; }) {
    if not is_name(name) {
        return .error(.invalid_name);
    }
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    // The game first, since a slot is there as long as its game file is. A sidecar left alone names none.
    for suffix in .{ GAME_SUFFIX, META_SUFFIX } {
        if let .error(.failed(failure)) := file.remove(slots.path(name, *suffix, context.temporary)!) {
            return .error(.failed(failure));
        }
    }
};

/// Writes `game` into a rotation of `keep` slots, `auto_0` and on: into the first that is empty, otherwise over the one
/// written longest ago. A slot that cannot be read is logged and left alone, since the reason may pass. Where no other
/// is left, one whose meta is damaged is written over, as that does not pass, and without such a one either nothing is
/// written and the error is `none_readable`.
pub const Slots.autosave := fn(
    slots: Slots,
    game: *$Game,
    keep: u32 = 3,
    meta_given: Meta = .{},
) -> Result(
    void,
    union {
        invalid_name;
        none_readable;
        not_found: file.NotFound;
        failed: file.Failure;
        unwritable: serde.Error;
        out_of_memory;
    },
)
requires keep >= 1 and keep <= AUTOSAVES_MAX
{
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut empty: ?u32 = .none;
    let mut oldest: ?struct { index: u32; number: u64; } = .none;
    let mut damaged: ?u32 = .none;
    let mut number_last: u64 = 0;
    for index in 0 .. keep {
        let name := f"{AUTOSAVE_PREFIX}{index}";
        if not slots.exists(name)! {
            empty = .some(empty.or(index));
            continue;
        }
        switch slots.meta_read(name, context.temporary) {
            case .value(there) {
                let number := there.autosave_number;
                number_last = math.max(number_last, number);
                let is_older := if let .some(other) := oldest { number < other.number } else { true };
                if is_older {
                    oldest = .some(.{ index, number });
                }
            }
            case .error(failure) {
                log.warn("an autosave cannot be read", .{ slot = name, failure });
                if let .corrupt(corrupt) := failure and (corrupt.cause is .damaged or corrupt.cause is .missing) {
                    damaged = .some(damaged.or(index));
                }
            }
        }
    }
    let target := if let .some(index) := empty {
        index
    } else if let .some(slot) := oldest {
        slot.index
    } else if let .some(index) := damaged {
        index
    } else {
        return .error(.none_readable);
    };
    let mut stamped := meta_given;
    stamped.kind = .auto;
    stamped.autosave_number = math.add_saturate(number_last, 1);
    slots.write(f"{AUTOSAVE_PREFIX}{target}", game, stamped)!;
    // What a longer rotation left behind would stand in the list forever. Last, so a failed write deletes nothing, and
    // the next autosave tries again what fails here.
    for index in keep .. AUTOSAVES_MAX {
        let name := f"{AUTOSAVE_PREFIX}{index}";
        if slots.meta_read(name, context.temporary) is .error(.failed(_)) {
            log.warn("an autosave past the rotation cannot be read and is left alone", .{ slot = name });
            continue;
        }
        if let .error(failure) := slots.delete(name) {
            log.warn("an autosave past the rotation could not be deleted", .{ slot = name, failure });
        }
    }
};
