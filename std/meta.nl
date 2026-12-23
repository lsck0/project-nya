//! Reflection and compile time, every primitive an `@intrinsic`, R-160, R-243, R-247.
scope meta;

/// The pointer `index` whole elements on from `pointer`, unchecked, R-277. A `*mut T` steps to a `*mut T`, so an element
/// is written exactly where the first one is, R-047.
@intrinsic("meta.element") pub const element: fn(pointer: *$T, index: u64) -> *T;
