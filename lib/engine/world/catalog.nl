//! Values of one type by name: the fields of a struct that has nothing else. The name is a field of it, `.goblin`, so a
//! misspelt one does not compile, and one `.nc` file holds them all, R-177:
//!
//! ```nya
//! const Monsters := struct { goblin: Monster; ogre: Monster; };
//! const MONSTERS := serde.nc_parse(Monsters, file.embed("monsters.nc"), meta.arena())!;
//!
//! catalog.entry(&MONSTERS, .ogre).health
//! ```
//!
//! While a program is hot, an edited file changes the constant in place at `hot.safe_point`, R-018. `Watch` says which
//! entries changed, for whatever was made from one: a spawned entity, a body's friction, a baked sound.
scope catalog;

const convert := scope "std/convert";
const hash := scope "std/hash";
const meta := scope "std/meta";
const value := scope "engine/world/value";

/// What the entries of `P` are.
pub const EntryOf := fn(P: type) -> type {
    return meta.fields(P)[0].type;
};

pub const is_catalog := fn(P: type) -> b8 {
    let mut is_whole := meta.require(meta.fields(P).count > 0, "a catalog has an entry");
    unroll for field in meta.fields(P) {
        is_whole = is_whole and meta.require(
            field.type == EntryOf(P),
            f"`{field.name}` is of another type than the first entry",
        );
        unroll for other in meta.fields(P) {
            is_whole = is_whole and meta.require(
                field.name == other.name or name_hash(field) != name_hash(other),
                f"`{field.name}` and `{other.name}` hash alike; rename one",
            );
        }
    }
    return is_whole;
};

/// One load: the entries are of one type and lie in declaration order without a gap, R-330, so the entry of a name is
/// the one that many places on from the first, whichever name it is.
pub const entry := fn(entries: *$P, name: meta.Field(P)) -> *EntryOf(P)
requires is_catalog(P)
{
    const FIRST := meta.fields(P)[0];
    return meta.element(&meta.field_get(*entries, FIRST), meta.enum_value(name));
};

/// What a saved value calls an entry by: it stays the same when entries are added or change places. Never 0.
pub const name_hash := fn(name: meta.Field($P)) -> u32 {
    unroll for field in meta.fields(P) {
        if field == name {
            const HASH := convert.truncate(u32, hash.of(field.name));
            return if HASH == 0 { 1 } else { HASH };
        }
    }
    unreachable("every name is a field");
};

/// The entry of that hash, `.none` once it is gone from the catalog.
pub const name_of := fn(P: type, hashed: u32) -> ?meta.Field(P) {
    unroll for field in meta.fields(P) {
        if name_hash(field) == hashed {
            return .some(field);
        }
    }
    return .none;
};

/// Remembers what the entries were when it was last asked.
pub const Watch := struct(P: type) {
    entries: *P;
    seen: P;
} requires is_catalog(P);

pub const Watch.create := fn(entries: *$P) -> Watch(P) {
    return .{ entries, seen = *entries };
};

pub const Edit := struct(P: type) {
    name: meta.Field(P);
    before: EntryOf(P);
    after: EntryOf(P);
};

/// The entries that changed since the last time, each once: `while let .some(edit) := watch.next() limit none`.
pub const Watch.next := fn(watch: *mut Watch($P)) -> ?Edit(P) {
    unroll for field in meta.fields(P) {
        let before := meta.field_get(watch.seen, field);
        let after := meta.field_get(*watch.entries, field);
        if not value.is_same(&before, &after) {
            meta.field_set(&mut watch.seen, field, after);
            return .some(.{ name = field, before, after });
        }
    }
    return .none;
};
