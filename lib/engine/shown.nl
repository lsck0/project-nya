//! How a plain value of the engine is seen while the program runs. A save copies it, so it never holds its entry on
//! `context.live`; its type attaches what the entry looks like and how it is filled:
//!
//! ```nya
//! pub const Wind.KIND: live.Kind = .{ name = "wind", numbers = .{ .{ name = "blown for", unit = .nanoseconds } } };
//!
//! pub const Wind.show := fn(wind: *Wind, object: live.Object) {
//!     context.live.set(object, 0, shown.nanoseconds(wind.age));
//! };
//! ```
//!
//! `app.run` opens an entry for every such value in the program's `#context.State`, however deep in its structs, names
//! it by its path, `player.health`, and shows it after each frame. The rest the program opens, shows and closes itself:
//!
//! - What stands in an array, a container or a world's entities: only the program knows which of a crowd somebody
//!   watches.
//! - What is behind a pointer: only the program knows when it ends.
//! - What is inside any generic type, a `thread.Mutex` among them, whose value is read under its lock alone.
//! - A value whose `show` asks for more than the object, which attaches no `KIND`.
//!
//! A value is read on its own thread alone, never by the one that looks, so a number is as old as the last frame.
scope shown;

const arena := scope "std/arena";
const convert := scope "std/convert";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";

// NUMBERS

/// Thousandths. What lies below zero is 0, so a number with a sign is shown as two, the second negated.
pub const thousandths := fn(number: f32) -> u64 {
    return convert.saturate(u64, math.round(f64.(number) * 1000.0));
};

pub const nanoseconds := fn(seconds: f64) -> u64 {
    return convert.saturate(u64, seconds * 1.0e9);
};

/// Which way something goes over the ground, in whole degrees from 0 to 359: 0 toward -z, north, and 90 toward +x,
/// east. `.none` where it goes nowhere.
pub const heading := fn(direction: f32x2) -> ?u64 {
    if direction.x == 0.0 and direction.y == 0.0 {
        return .none;
    }
    let degrees := math.round(math.degrees(math.atan2(direction.x, -direction.y)));
    return .some(convert.saturate(u64, if degrees < 0.0 { degrees + 360.0 } else { degrees }));
};

// NAMES

/// How many names the table keeps. The ids of later ones are shown as they are.
pub const NAMES_MAX: u64 = 4096;

/// What the names may take together.
const NAMES_BYTES_MAX: u64 = 1 << 24;

/// The names behind ids that are hashes of them, for a value that keeps the id alone, as a character does the clip it
/// plays: its `show` has no table at hand to look in. All of them share one space, so an id has one name whatever it is
/// of. Only the thread that owns the device reads and writes them; there is no lock.
#context.Field.{ name = "shown_names" }
pub const Names := struct {
    memory: ?arena.Arena = .none;
    by_id: map.Map(u64, String) = .{};
    is_full_told: b8 = false;
};

pub const NameError := union {
    /// Two names with one id, so whoever goes by the id takes one for the other.
    clash: struct { known: String; added: String; };
    out_of_memory;
};

/// Keeps a copy of `name`, until `names_close`. The same one again changes nothing.
pub const name_add := fn(id: u64, name: String) -> Result(void, NameError) {
    let names := &mut context.shown_names;
    if let .some(known) := names.by_id.get(id) {
        if known != name {
            return .error(.clash(.{ known, added = name }));
        }
        return;
    }
    if names.by_id.count >= NAMES_MAX {
        if not names.is_full_told {
            names.is_full_told = true;
            log.warn("the table of names is full, so later ids are shown as numbers", .{ capacity = NAMES_MAX, name });
        }
        return;
    }
    if names.memory is .none {
        names.memory = .some(arena.Arena.create(.{ name = "shown names", capacity_bytes = NAMES_BYTES_MAX })!);
    }
    let .some(memory) := &mut names.memory else {
        unreachable;
    };
    // The map takes the thread's allocator, which would end before the names do.
    if names.by_id.count == 0 {
        names.by_id = .create(memory);
    }
    names.by_id.put(id, arena.print(memory, name)!)!;
};

pub const name_of := fn(id: u64) -> ?String {
    return context.shown_names.by_id.get(id);
};

/// Writes the name of `id` into the object's text at `place`: the id itself where nobody added a name, and nothing
/// without an id.
pub const name_show := fn(object: live.Object, place: u64, id: ?u64) {
    let .some(asked) := id else {
        context.live.text_set(object, place, "");
        return;
    };
    if let .some(name) := name_of(asked) {
        context.live.text_set(object, place, name);
    } else {
        let mut digits := meta.unwritten(u8[ID_TEXT_BYTES]);
        context.live.text_set(object, place, id_text(asked, digits[..]));
    }
};

const ID_DIGITS := "0123456789abcdef";
/// `#` and the 16 digits of an id.
const ID_TEXT_BYTES: u64 = 17;

/// `#00000000000000ff`, written into `room`: nothing is taken from the arena for an id that is shown each frame.
const id_text := fn(id: u64, room: Slice(*mut u8)) -> String
requires room.count == ID_TEXT_BYTES
{
    room[0] = '#';
    for index in 0 .. 16 {
        room[16 - index] = ID_DIGITS.bytes()[(id >> (4 * index)) & 15];
    }
    let .value(shown) := text.from_utf8(room) else {
        unreachable("hexadecimal digits are UTF-8");
    };
    return shown;
};

/// Forgets every name, once nothing is shown any more. `app.end` does it.
pub const names_close := fn() {
    let names := &mut context.shown_names;
    if let .some(memory) := &mut names.memory {
        memory.destroy();
    }
    *names = .{};
};

// A WHOLE STATE

const is_shown := fn(T: type) -> b8 {
    return meta.is_attached(T, "KIND") and meta.is_attached(T, "show");
};

/// Whether the walk goes into `T`'s fields.
const is_open := fn(T: type) -> b8 {
    return meta.kind(T) is .struct and meta.generic(T) == void;
};

const shown_count := fn(T: type) -> u64
limit depth 64
{
    if is_shown(T) {
        return 1;
    }
    let mut count: u64 = 0;
    if is_open(T) {
        unroll for field in meta.fields(T) {
            count += shown_count(field.type);
        }
    }
    return count;
};

/// Opens one entry for each shown value in `state`, in the order of its fields. `memory` keeps them beside the state,
/// where neither a save nor a snapshot of it finds them. `close` them on the same thread.
pub const open := fn(
    state: *mut $S,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*mut live.Object), arena.OutOfMemory) {
    let objects := memory.push_slice(live.Object, shown_count(S), site)!;
    defer(.error) close(objects);
    let mut place: u64 = 0;
    entries_open(S, "", objects, &mut place, site)!;
    show(state, objects);
    return .value(objects);
};

const entries_open := fn(
    T: type,
    path: String,
    objects: Slice(*mut live.Object),
    place: *mut u64,
    site: meta.Location,
) -> Result(void, arena.OutOfMemory)
limit depth 64
{
    if is_shown(T) {
        objects[*place] = context.live.open(&T.KIND, path, site);
        *place += 1;
    } else if is_open(T) {
        unroll for field in meta.fields(T) {
            if shown_count(field.type) > 0 {
                let inner := if path.count == 0 {
                    field.name
                } else {
                    f"{path}.{field.name}".copy(context.temporary)!
                };
                entries_open(field.type, inner, objects, place, site)!;
            }
        }
    }
};

/// Fills the entries `open` made for this state. After a save was loaded over it, the same ones go on.
@trace("shown.show")
pub const show := fn(state: *mut $S, objects: Slice(*live.Object)) {
    let mut place: u64 = 0;
    entries_show(state, objects, &mut place);
};

const entries_show := fn(value: *mut $T, objects: Slice(*live.Object), place: *mut u64)
limit depth 64
{
    if is_shown(T) {
        value.show(objects[*place]);
        *place += 1;
    } else if is_open(T) {
        unroll for field in meta.fields(T) {
            if shown_count(field.type) > 0 {
                entries_show(meta.field_pointer(value, field), objects, place);
            }
        }
    }
};

pub const close := fn(objects: Slice(*mut live.Object)) {
    for object in objects {
        _ = context.live.close(*object);
        *object = .{};
    }
};
