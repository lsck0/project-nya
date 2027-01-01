//! Reflection and compile time, every primitive an `@intrinsic`, R-160, R-243, R-247.
scope meta;

/// The literal a literal hook takes, unread, R-280; it exists at compile time alone.
@intrinsic("meta.Literal") pub const Literal: type;
/// The code a macro returns, R-053; it exists at compile time alone.
@intrinsic("meta.Code") pub const Code: type;

/// Room for `count` values of `T`, one after another, R-277.
@intrinsic("meta.storage") pub const storage: fn(T: type, count: u64) -> type;
/// The pointer to the first value of a `meta.storage`, R-277.
@intrinsic("meta.storage_start") pub const storage_start: fn(storage: *storage($T, $count)) -> *T;
@intrinsic("meta.storage_start") pub const storage_start: fn(storage: *mut storage($T, $count)) -> *mut T;
/// The bit at `index` of a packed `meta.storage`, unchecked, R-277.
@intrinsic("meta.storage_bit") pub const storage_bit: fn(storage: *storage(b1, $count), index: u64) -> b1;
/// Writes the bit at `index` of a packed `meta.storage`, unchecked, R-277.
@intrinsic("meta.storage_bit_set", .{ effect = true })
pub const storage_bit_set: fn(storage: *mut storage(b1, $count), index: u64, value: b1);
/// A struct from its named fields, or a `meta.storage` from its values in order, R-280.
@intrinsic("meta.storage_literal") pub const storage_literal: fn(T: type, literal: Literal) -> Code;
/// The pointer `index` whole values on from `pointer`, unchecked, R-247, R-277.
@intrinsic("meta.element") pub const element: fn(pointer: $P, index: u64) -> P;
/// An aligned pointer that nothing reads through, R-277.
@intrinsic("meta.dangling") pub const dangling: fn(P: type) -> P;
/// The zero of `T`, all its bytes zero, an error for a type without one, R-117.
@intrinsic("meta.zero") pub const zero: fn(T: type) -> T;
/// The declared default of `T`, or without one its zero, R-117.
@intrinsic("meta.default") pub const default: fn(T: type) -> T;
/// The bytes of a value whose type has no padding, no pointer and a value for every bit pattern, R-331.
@intrinsic("meta.bytes") pub const bytes: fn(value: *$T) -> Slice(*u8);
@intrinsic("meta.bytes_mut") pub const bytes_mut: fn(value: *mut $T) -> Slice(*mut u8);
/// The size of `T` in bytes, R-330.
@intrinsic("meta.size_of") pub const size_of: fn(T: type) -> u64;
/// The alignment of `T` in bytes, R-330.
@intrinsic("meta.align_of") pub const align_of: fn(T: type) -> u64;
/// The integer of an enum's value, R-037.
@intrinsic("meta.enum_value") pub const enum_value: fn(value: $E) -> u64;
/// The values an enum names, in declaration order, R-037.
@intrinsic("meta.values") pub const values: fn(E: type) -> Slice(*E);
/// What kind of type `T` is, R-160.
@intrinsic("meta.kind") pub const kind: fn(T: type) -> Kind;
/// The value of the first tag of type `Tag` before the declaration of `T`, `.none` without one, R-175.
@intrinsic("meta.tag_find") pub const tag_find: fn(T: type, Tag: type) -> Option(Tag);
/// An entry of a `requires` that holds when `condition` does, whose failure prints `help`, R-082.
@intrinsic("meta.require") pub const require: fn(condition: b8, help: String) -> b8;
/// The bytes of a `@c_union` read as its member of type `T`, unchecked: C says beside it which member it holds, R-227.
@intrinsic("meta.c_union_read") pub const c_union_read: fn(T: type, value: $U) -> T;
/// Ends the thread's run with a kind of R-121 and a message.
@intrinsic("meta.trap", .{ effect = true }) pub const trap: fn(kind: TrapKind, message: String) -> noreturn;

/// The type of a `.count`, `u64`, and `u32` where the target's pointers are 4 bytes, R-012.
@intrinsic("meta.Count") pub const Count: type;
/// `value` as a count, which traps with kind `overflow` where the target's count does not hold it, R-012.
@intrinsic("meta.count_of") pub const count_of: fn(value: u64) -> Count;
