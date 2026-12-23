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
/// What kind of type `T` is, R-160.
@intrinsic("meta.kind") pub const kind: fn(T: type) -> Kind;
/// Ends the thread's run with a kind of R-121 and a message.
@intrinsic("meta.trap", .{ effect = true }) pub const trap: fn(kind: TrapKind, message: String) -> noreturn;
