//! Definitions from a data file, typed while compiling: the records of an `.nc` file, an enum with one value per record
//! made from their ids, and a table from the one to the other. Code that names an item the file lacks does not compile,
//! and finding a record never fails.
//!
//! ```nya
//! const ItemRecord := struct { id: String; name: String; weight_kg: f32; stack_max: u32; };
//! const ITEMS := serde.nc_parse(Slice(*ItemRecord), file.embed("items.nc"), meta.arena())!;
//! const Item := book.Id(ITEMS);
//! const CATALOG := Keyed.from(Item, inventory.Carried, fn(item) .{
//!     stack_max = book.get(ITEMS, item).stack_max,
//!     weight_kg = book.get(ITEMS, item).weight_kg,
//! });
//! ```
//!
//! An edit of the file is an edit of the program: `nya watch` checks it and patches the running one, and one that is
//! wrong is refused with its place while the old one runs on.
scope book;

const .{ list, meta, text } := scope "std";
const keyed := scope "std/keyed";

pub const ID_BYTES_MAX: u64 = 32;

/// The enum of the records' ids, in the order of the file. An id is lowercase letters, digits and `_`, begins with no
/// digit and stands once.
pub const Id := fn($records: Slice(*$Record)) -> type {
    let mut names := list.DynamicArray(String).create(meta.arena());
    for record in records {
        if not is_id(record.id) {
            meta.fail_at_value(record.id, "an id is 1 to 32 lowercase letters, digits and `_`, no digit first");
        }
        for name in names {
            if *name == record.id {
                meta.fail_at_value(record.id, "another record has this id");
            }
        }
        if names.push(record.id) is .error(_) {
            meta.trap(.out_of_memory, "the ids of a book");
        }
    }
    return meta.enum_make(names.items);
};

const is_id := fn(id: String) -> b8 {
    let bytes := id.bytes();
    if bytes.count == 0 or bytes.count > ID_BYTES_MAX or text.is_digit(bytes[0]) {
        return false;
    }
    for byte in bytes {
        if not ((*byte >= 'a' and *byte <= 'z') or text.is_digit(*byte) or *byte == '_') {
            return false;
        }
    }
    return true;
};

/// The record of `id`, `Id(records)` being its enum.
pub const get := fn(records: Slice(*$Record), id: $Name) -> *Record
requires Name: Enumeration
{
    return &records[keyed.position_of(id)];
};
