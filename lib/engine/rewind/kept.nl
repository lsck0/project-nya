//! State that goes back in time with the world: a physics space, the shots in flight, the questions a router has yet to
//! answer. A type attaches the functions of `Kept` to itself, without importing this file, and `rewind.History` calls
//! them on every part of the program's struct.
//!
//! ```nya
//! const Rest := struct {
//!     bodies: physics.spatial.Bodies(Monster, Layer);  // a `Kept`
//!     router: *mut nav.Router;                         // kept through the pointer
//!     dice: random.State;                              // plain, copied as it is
//!     arena: struct { shots: projectile.Pool(Monster, Damage); wave: u32; };
//! };
//! ```
//!
//! A program writes nothing for its own struct: each field is plain, a `Kept`, a pointer to one, or a struct of those.
//! A tween on the game's clock is a plain value like any other, so it goes along. What is only a cache, which a tick
//! checks before it reads it, may stay outside.
//!
//! | step | calls | on a failure |
//! |---|---|---|
//! | the history is made | `copy_create` for each moment | the copies made so far are destroyed, and none is made |
//! | a tick is kept | the digests, the world's copy, `copy_take` of each part | the moment is not kept and is counted |
//! | going back | `copy_ready` of each part | nothing has changed |
//! | | the world, `copy_restore` of each part | cannot fail |
//! | the history ends | `copy_destroy` of each copy | cannot fail |
//!
//! Parts come in the order of the fields. All of it happens between two ticks, so whatever names something in another
//! part, an entity its body, comes back with it from the same tick.
//!
//! - No part reads another in any of these calls, since the other may be from either side of the jump. What it has to
//!   know, it notes in a tick: physics notes on a body whether its entity is `.lasting`, whose place and motion then
//!   stay as they are now, as the world leaves the entity's own fields.
//! - What a restore leaves alone is no part of `digest`, or every tick run again would come out different. Nor is what
//!   only follows from it. A lantern on a `.lasting` camera counts with its place relative to the camera, which goes
//!   back, and not with its place in the world, which does not. The same holds for a body that hangs there. A tick that
//!   reads such a place in the world, or hangs or places something under a `.lasting` entity, does come out different,
//!   and rightly so.
//! - No two parts share an arena, and none adopts another's: putting one back would undo what `copy_ready` promised of
//!   the other. A part of several arenas asks `Arena.restore_ready` of each, then `Arena.restore_readied`.
//! - The `memory` the history and its copies are made in is no part's either, or going back would wipe the history. It
//!   outlasts the history without a `scope_end` or a `reset` below it, since `copy_take` may still push there.
//! - A revision names a content. It comes back with that content and is never given to another one, on either side of a
//!   jump or in another level, so what was built on it is rightly still good. A count that starts at 0 and is copied
//!   breaks this; a 64-bit hash of the content holds it.
//! - A reload of code that changes a field of a part, of its `Copy` or of the program's struct runs `main` again. The
//!   language sees to it, R-029, and no part has to: a history in `context.state` whose layout changed is not carried
//!   over, and without a `migrate` hook the old program goes on and names the field.
//! - Work under way on other threads is copied as its questions and the tick each answer is due. Going back drops the
//!   work and asks again. When an answer arrives follows from the ticks alone.
//! - Names, options and the entry in `context.live` are no part of a copy.
scope kept;

const arena := scope "std/arena";
const error := scope "std/error";
const hash := scope "std/hash";
const io := scope "std/io";
const iter := scope "std/iter";
const meta := scope "std/meta";
const text := scope "std/text";
const value := scope "engine/world/value";

/// How deep structs of parts may nest.
const DEPTH_MAX := 32;

pub const Kept := struct {};
pub const Kept.Copy: type;
/// A copy that holds nothing yet. It has room for the most the value can hold, or `copy_take` makes room and may fail.
/// It may point to storage of the value, so a history ends before the parts it keeps. A history has over a hundred.
///
/// The copy notes whose it is by a number no other value of this run ever had. An address does not do: another value
/// may be made where this one stood.
pub const Kept.copy_create: fn(kept: *Self, memory: *mut arena.Arena) -> Result(Self.Copy, error.Error);
/// Gives back what is not in the `memory` it was made in.
pub const Kept.copy_destroy: fn(copy: *mut Self.Copy);
/// Replaces what the copy held, and changes nothing that a tick or `digest` could see. After an error the copy holds
/// nothing and can be taken again.
pub const Kept.copy_take: fn(kept: *mut Self, copy: *mut Self.Copy) -> Result(void, error.Error);
/// All of going back that can fail: whether the copy holds something and is this value's, and the memory it takes. It
/// changes nothing that a tick or `digest` could see, since another part may refuse after it.
pub const Kept.copy_ready: fn(kept: *mut Self, copy: *Self.Copy) -> Result(void, error.Error);
/// Comes right after a `copy_ready` that went well.
pub const Kept.copy_restore: fn(kept: *mut Self, copy: *Self.Copy);
/// The same for two values that go on alike, so no revision that depends on the past, no count of work done, no address
/// and nothing `copy_restore` leaves as it is now is in it. All else that decides a later tick is, also the order in
/// which free places are given away.
pub const Kept.digest: fn(kept: *Self) -> u64;

/// Which part could not be copied or go back, and why.
pub const Failure := union {
    /// The way to it from the program's struct, `arena.shots`, empty when that is the part itself. In
    /// `context.temporary`.
    part: struct { name: String; cause: error.Error; };
};

pub const Failure.format := fn(failure: *Failure, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    switch *failure {
        case .part(it): { out.write(f"`{it.name}`: {it.cause}")!; };
    }
};

const caused := fn(taken: Result($T, error.Error)) -> Result(T, Failure) {
    return switch taken {
        case .value(made): { .value(made) };
        case .error(cause): { .error(.part(.{ name = "", cause })) };
    };
};

const way_to := fn(field: String, inner: String) -> String {
    return if inner.count == 0 { field } else { f"{field}.{inner}" };
};

/// `failure` as the struct around `field` tells it.
const outwards := fn(field: String, failure: Failure) -> Failure {
    return switch failure {
        case .part(it): { .part(.{ name = way_to(field, it.name), cause = it.cause }) };
    };
};

const has_copies := fn(T: type) -> b8 {
    return meta.is_attached(T, "copy_take");
};

/// Whether a history can hold a `T` beside the world. Tells a program which field cannot go along.
pub const is_kept := fn(T: type) -> b8
limit depth DEPTH_MAX
{
    if has_copies(T) or value.is_plain_in_run(T) {
        return true;
    } else if let .some(pointer) := meta.pointer(T) {
        return meta.require(
            pointer.is_mutable and has_copies(pointer.target),
            "a history follows a pointer only when it is `*mut` and its target has the functions of `rewind.Kept`",
        );
    } else if not (meta.kind(T) is .struct or meta.kind(T) is .tuple) {
        // An array, an optional and a union of a `Kept` have no fixed parts to go through.
        return meta.require(false, "a history holds plain values, a `rewind.Kept`, and structs and tuples of those");
    }
    let mut all := true;
    unroll for field in meta.fields(T) {
        all = all and meta.require(is_kept(field.type), f"`{field.name}` cannot go back in time with the world");
    }
    return all;
};

/// What a history has for each moment of a `T`: its own `Copy`, a plain value itself, a struct field by field.
pub const CopyOf := fn(T: type) -> type
requires is_kept(T)
limit depth DEPTH_MAX
{
    if has_copies(T) {
        return T.Copy;
    } else if value.is_plain_in_run(T) {
        return T;
    } else if let .some(pointer) := meta.pointer(T) {
        return pointer.target.Copy;
    }
    let mut parts: meta.FieldInfo[] = .create(meta.arena());
    for field in meta.fields(T) {
        if parts.push(meta.field_make(field.name, CopyOf(field.type))) is .error(_) {
            meta.trap(.out_of_memory, "no memory is left for the copy of a struct's parts");
        }
    }
    return meta.struct_make(parts.items);
};

pub const create := fn(part: *mut $T, memory: *mut arena.Arena) -> Result(CopyOf(T), Failure)
requires is_kept(T)
limit depth DEPTH_MAX
{
    if has_copies(T) {
        return caused(part.copy_create(memory));
    } else if value.is_plain_in_run(T) {
        return .value(*part);
    } else if meta.kind(T) is .pointer {
        return caused((*part).copy_create(memory));
    }
    let mut copy := meta.unwritten(CopyOf(T));
    unroll for (index, field) in meta.fields(T) |> iter.enumerate() {
        switch create(meta.field_pointer(part, field), memory) {
            case .value(made): { meta.field_set(&mut copy, meta.fields(CopyOf(T))[index], made); };
            case .error(failure): {
                fields_destroy(T, &mut copy, index);
                return .error(outwards(field.name, failure));
            };
        }
    }
    return .value(copy);
};

/// `T` is the value's type, which its copy does not tell.
pub const destroy := fn(T: type, copy: *mut CopyOf(T))
requires is_kept(T)
limit depth DEPTH_MAX
{
    if has_copies(T) {
        T.copy_destroy(copy);
    } else if value.is_plain_in_run(T) {
        // It holds nothing to give back.
    } else if let .some(pointer) := meta.pointer(T) {
        pointer.target.copy_destroy(copy);
    } else {
        fields_destroy(T, copy, meta.fields(T).count);
    }
};

/// The first `count` of them, which is as far as `create` came.
const fields_destroy := fn(T: type, copy: *mut CopyOf(T), count: u64)
limit depth DEPTH_MAX
{
    unroll for (index, field) in meta.fields(T) |> iter.enumerate() {
        if index < count {
            destroy(field.type, meta.field_pointer(copy, meta.fields(CopyOf(T))[index]));
        }
    }
};

/// Stops at the first part that fails. The copy is then whole in none of its parts and must not be put back.
pub const take := fn(part: *mut $T, copy: *mut CopyOf(T)) -> Result(void, Failure)
requires is_kept(T)
limit depth DEPTH_MAX
{
    if has_copies(T) {
        caused(part.copy_take(copy))!;
    } else if value.is_plain_in_run(T) {
        *copy = *part;
    } else if meta.kind(T) is .pointer {
        caused((*part).copy_take(copy))!;
    } else {
        unroll for (index, field) in meta.fields(T) |> iter.enumerate() {
            let into := meta.field_pointer(copy, meta.fields(CopyOf(T))[index]);
            if let .error(failure) := take(meta.field_pointer(part, field), into) {
                return .error(outwards(field.name, failure));
            }
        }
    }
    return .value(.{});
};

/// Whether `restore` can go ahead. Every part is asked before any changes.
pub const ready := fn(part: *mut $T, copy: *mut CopyOf(T)) -> Result(void, Failure)
requires is_kept(T)
limit depth DEPTH_MAX
{
    if has_copies(T) {
        caused(part.copy_ready(copy))!;
    } else if value.is_plain_in_run(T) {
        // A plain value takes its copy whatever it is.
    } else if meta.kind(T) is .pointer {
        caused((*part).copy_ready(copy))!;
    } else {
        unroll for (index, field) in meta.fields(T) |> iter.enumerate() {
            let from := meta.field_pointer(copy, meta.fields(CopyOf(T))[index]);
            if let .error(failure) := ready(meta.field_pointer(part, field), from) {
                return .error(outwards(field.name, failure));
            }
        }
    }
    return .value(.{});
};

/// Only after a `ready` that went well, with nothing between.
pub const restore := fn(part: *mut $T, copy: *mut CopyOf(T))
requires is_kept(T)
limit depth DEPTH_MAX
{
    if has_copies(T) {
        part.copy_restore(copy);
    } else if value.is_plain_in_run(T) {
        *part = *copy;
    } else if meta.kind(T) is .pointer {
        (*part).copy_restore(copy);
    } else {
        unroll for (index, field) in meta.fields(T) |> iter.enumerate() {
            restore(meta.field_pointer(part, field), meta.field_pointer(copy, meta.fields(CopyOf(T))[index]));
        }
    }
};

/// Whether a `T` is one part, with one digest, and not a struct of several.
const is_one := fn(T: type) -> b8 {
    return has_copies(T) or value.is_plain_in_run(T) or meta.kind(T) is .pointer;
};

/// How many digests a `T` has.
pub const digests_count := fn(T: type) -> u64
requires is_kept(T)
limit depth DEPTH_MAX
{
    if is_one(T) {
        return 1;
    }
    let mut count: u64 = 0;
    unroll for field in meta.fields(T) {
        count += digests_count(field.type);
    }
    return count;
};

/// One digest a part, in the order of the fields.
pub const digests_write := fn(part: *mut $T, out: Slice(*mut u64))
requires is_kept(T) and out.count == digests_count(T)
limit depth DEPTH_MAX
{
    if has_copies(T) {
        out[0] = part.digest();
    } else if value.is_plain_in_run(T) {
        let mut hasher := hash.Hasher.create(0);
        value.digest(&mut hasher, part);
        out[0] = hasher.finish();
    } else if meta.kind(T) is .pointer {
        out[0] = (*part).digest();
    } else {
        let mut at: u64 = 0;
        unroll for field in meta.fields(T) {
            const EACH := digests_count(field.type);
            digests_write(meta.field_pointer(part, field), out[at .. at + EACH]);
            at += EACH;
        }
    }
};

/// The way to the part whose digest stands at `index`, as in `Failure`.
pub const part_name := fn(T: type, index: u64) -> String
requires is_kept(T) and index < digests_count(T)
limit depth DEPTH_MAX
{
    if is_one(T) {
        return "";
    }
    let mut at: u64 = 0;
    unroll for field in meta.fields(T) {
        const EACH := digests_count(field.type);
        if index >= at and index < at + EACH {
            return way_to(field.name, part_name(field.type, index - at));
        }
        at += EACH;
    }
    return "";
};
