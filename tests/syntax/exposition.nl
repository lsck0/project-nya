//! Every legal form of nya's syntax, each variant once, by topic. The number behind a heading is the requirement of
//! docs/LANGUAGE_SPEC.md that brings the form.
//!
//! A line `// not yet: P<n>` marks the declaration under it as one the parser refuses until phase n, and
//! `// not checked yet: P<n>` as one that parses and that the checker refuses until phase n. With `, P<m> first` behind it
//! the checker stops at a form of phase m that stands in it too. Every other declaration parses, is formatted and checks
//! clean.

// The scope line, and the marks that follow it: R-238, R-229, R-270.
scope exposition;
@single
@override_syntax

// Imports: a file, a directory, a file with its parameters set: R-021, R-026, R-238.
const io := scope "std/io";
const meta := scope "std/meta";
const std := scope "std";
// not checked yet: P5
const schema := scope "std/orm/schema"(.{ models = .{ Extent } });

// Names taken out of a scope: some, one under a new name, one of a scope inside it, exported ones: R-021, R-092.
const .{ println as say } := scope "std/io";
const iter := scope "std/iter";
const .{ arena, error, process as this_process } := scope "std";
const .{ io = .{ print as write_text } } := scope "std";
const .{ print } := io;
pub const .{ position, vertex_index as vertex_number } := scope "std/gpu";

const imports_used := fn() {
    io.print("a file");
    say("a new name");
    print("taken out of a bound scope");
};

const imports_used_directory := fn() {
    std.io.println("a directory");
    write_text("a scope inside it");
};

// not checked yet: P5
const imports_used_parameters := fn() -> u64 {
    return meta.declarations(schema).count;
};

// The header block, forward declarations of a type, a function, an attached function and a value: R-256.
// not checked yet: P5
const Forward: type;
// not checked yet: P5
const forward_sum: fn(first: u32, second: u32) -> u32;
// not checked yet: P5
const Forward.total: fn(forward: *Forward) -> u32;
// not checked yet: P5
const FORWARD_LIMIT: u32;
// not checked yet: P5
pub const forward_run: fn();

const Forward := struct {
    first: u32 = 1;
    second: u32 = 2;
};
const forward_sum := fn(first: u32, second: u32) -> u32 {
    return first + second;
};
const Forward.total := fn(forward: *Forward) -> u32 {
    return forward_sum(forward.first, forward.second);
};
const FORWARD_LIMIT: u32 = 8;
pub const forward_run := fn() {
    Forward.{}.total();
};

// A scope in place, at the top and in a body, and a scope inside a scope: R-238.
// not checked yet: P5
const geometry := scope {
    pub const area := fn(width: f32, height: f32) -> f32 {
        return width * height;
    };

    pub const units := scope {
        pub const METER := 1;
    };
};

// not checked yet: P5
const scopes_used := fn() -> f32 {
    return geometry.area(2, 2.5);
};

// not checked yet: P5
const scopes_used_inside := fn() -> u32 {
    const local := scope {
        pub const LOCAL_COUNT := 2;
    };
    const .{ LOCAL_COUNT as local_count } := local;
    const .{ units = .{ METER } } := geometry;
    return local_count + METER;
};

// Comments: `//!` above the scope line, `//`, and `///` on a declaration, a field, a variant and a value: R-122.
/// A struct with a documented field.
const Documented := struct {
    /// The first field.
    first: u32 = 0; // behind a field
    // between two fields
    second: u32 = 0;
};

const DocumentedKind := union {
    /// The variant without a payload.
    empty;
    /// The variant with one.
    full: u32;
};

/// An enum
/// over two lines.
const DocumentedOrder := enum {
    /// The first value.
    before;
    after;
};

// Identifiers: letters, digits and `_`, a letter or `_` first: R-122.
const identifiers := fn() -> s32 {
    let a := 1;
    let snake_case_2 := 2;
    let _leading := 3;
    let word_of_a_clause := 4;
    let iterations := 5;
    return a + snake_case_2 + _leading + word_of_a_clause + iterations;
};

// Integer literals, every base, with and without separators: R-262, R-261.
const INTEGER_ZERO := 0;
const INTEGER_DECIMAL := 1234567890;
const INTEGER_SEPARATED := 1_000_000;
const INTEGER_HEXADECIMAL := 0xDEAD_BEEF;
const INTEGER_OCTAL := 0o755;
const INTEGER_BINARY := 0b1010_0101;
const INTEGER_NEGATIVE := -7;
const INTEGER_WIDE: u128 = 0xFFFF_FFFF_FFFF_FFFF_FFFF_FFFF_FFFF_FFFF;

// Float literals, with a point, an exponent or both, decimal and hexadecimal: R-262.
const FLOAT_POINT := 1.5;
const FLOAT_EXPONENT := 1e9;
const FLOAT_EXPONENT_SIGNED := 1e+9;
const FLOAT_BOTH := 2.5e-3;
const FLOAT_SEPARATED := 1_000.000_1;
const FLOAT_HEXADECIMAL := 0x1.8p3;
const FLOAT_HEXADECIMAL_WHOLE := 0x1p-126;
const FLOAT_HEXADECIMAL_LONG := 0x1.FFFFFEp127;
const FLOAT_NEGATIVE := -0.5;

// Character literals, every escape: R-100, R-106.
const CHARACTER_PLAIN := 'a';
const CHARACTER_SCALAR_SHORT := '\u{20AC}';
const CHARACTER_NEWLINE := '\n';
const CHARACTER_TAB := '\t';
const CHARACTER_ZERO := '\0';
const CHARACTER_BACKSLASH := '\\';
const CHARACTER_QUOTE := '\'';
const CHARACTER_DOUBLE_QUOTE := '\"';
const CHARACTER_BYTE := '\x7F';
const CHARACTER_SCALAR := '\u{1F600}';
const CHARACTER_AS_BYTE: u8 = 'a';

// Boolean literals: R-030.
const BOOLEAN_TRUE := true;
const BOOLEAN_FALSE := false;

// String literals, every escape, a line break in one and a joined line: R-106.
const STRING_EMPTY := "";
const STRING_PLAIN := "plain";
const STRING_ESCAPES := "newline \n tab \t zero \0 backslash \\ quote \" single \' scalar \u{1F600}";
const STRING_LINES := "first line
second line";
const STRING_JOINED := "one line, \
    written on two";
const STRING_TO_C: *u8 = "a pointer to bytes a zero ends";

// The formatted literal: holes, width, alignment, fill, type, precision, holes in an option, braces: R-281, R-209.
// not checked yet: P5
const formatted := fn(count: u32, ratio: f32, name: String) {
    let width: u32 = 8;
    let plain := f"no hole";
    let hole := f"{count}";
    let holes := f"{count + 1} and {name.count}";
    let wide := f"{count:4}";
    let left := f"{name:<8}";
    let right := f"{name:>8}";
    let middle := f"{name:^8}";
    let filled := f"{name:*^8}";
    let hexadecimal := f"{count:x}";
    let hexadecimal_filled := f"{count:0>8x}";
    let debug := f"{name:?}";
    let precise := f"{ratio:.2}";
    let precise_wide := f"{ratio:>8.2}";
    let width_given := f"{count:0>{width}}";
    let precision_given := f"{ratio:.{width}}";
    let braces := f"{{ braces }}";
    let chosen := f"{if count > 0 { count } else { width }}";
    let escaped := f"a \"quote\" and a line \n";
};

// Literals named by a function: a function returning a value, a type, and a macro of a library: R-195, R-281.
// not checked yet: P5
const shouted := fn($text: String) -> String {
    return text;
};

// not checked yet: P5
const re := scope "std/re";
const sql := scope "std/sql";
// not checked yet: P5
const prefixed := fn() -> String {
    return shouted"raw \" text with a \ in it";
};
// not checked yet: P5
const prefixed_of_library := fn(after: u32) {
    let expression := re"[a-z]+";
    let query := sql"select id from todos where id > {after}";
};

// Struct literals: typed, a field under its own name, over several lines, the defaults, by place: R-102, R-118.
const Extent := struct {
    width: u32 = 0;
    height: u32 = 0;
};

const struct_literals := fn(width: u32, height: u32) -> Extent {
    let typed := Extent.{ width = 3, height = 4 };
    let short := Extent.{ width, height };
    let mixed := Extent.{ width, height = 4 };
    let lines := Extent.{
        width = typed.width * short.width + mixed.width * 1_000_000,
        height = typed.height * short.height + mixed.height * 1_000_000,
    };
    let empty := Extent.{};
    let placed: ?Extent = .{ width = 1, height = 2 };
    let read := Extent.{ height = 4, width = 3 }.width;
    return .{ width = lines.width + empty.width, height = lines.height + read };
};

// The fields a literal does not name, taken from another value: R-118.
// not yet: P3
const struct_literals_filled := fn(options: Extent, pointer: *Extent) -> Extent {
    let filled := Extent.{ width = 1, ..options };
    let copied := Extent.{ ..filled };
    return .{ height = copied.height, ..(*pointer) };
};

// A literal given to a `$T` parameter makes an anonymous struct: R-102, R-213.
// not checked yet: P5
const literal_reflected := fn(count: u32) {
    io.print_fields("label", .{ count, doubled = count * 2 });
};

// Array literals: a stated count, the defaults, nested, over several lines, a counted one: R-277, R-280.
const array_literals := fn() {
    let stated := u32[3].{ 1, 2, 3 };
    let empty := u32[4].{};
    let nested := u8[2][3].{ .{ 1, 2, 3 }, .{ 4, 5, 6 } };
    let lines := u64[4].{
        1_000_000_000_000_000_000,
        2_000_000_000_000_000_000,
        3_000_000_000_000_000_000,
        4_000_000_000_000_000_000,
    };
};

// not checked yet: P5
const ARRAY_COUNTED := String[_].{ "one", "two" };
const array_of_ranges := fn(count: u32) {
    let ranges := Range(u32)[2].{ ..3, ..count };
};

// Slice, vector and matrix literals, a vector built of vectors: R-280, R-045.
const SLICE_OF_CONSTANTS := Slice(*u32).{ 1, 2, 3 };
const SLICE_EMPTY := Slice(*u32).{};

// not checked yet: P3
const vector_literals := fn() {
    let velocity := f32x3.{ 3, 4, 0 };
    let flipped := f32x3.{ velocity.yx, velocity.z };
    let half := f16x4.{ 0.5, 0.5, 0.5, 0.5 };
    let identity := f32x2x2.{ .{ 1, 0 }, .{ 0, 1 } };
};

// Tuple literals and their fields: R-213, R-262.
const tuple_literals := fn() -> (u32, b8) {
    let pair := (u32.(1), true);
    let nested := (pair, 'a');
    let inner := nested.0.1;
    return (pair.0, pair.1);
};

// Enum, union and option literals, from the place and from the type: R-102, R-118, R-034.
const Heading := enum u8 {
    north;
    south;
};

const Shape := union {
    circle: f32;
    rectangle: Extent;
    point;
};

// not checked yet: P6
const union_literals := fn() -> Shape {
    let placed: Heading = .north;
    let typed := Heading.south;
    let circle := Shape.circle(0.5);
    let rectangle := Shape.rectangle(.{ width = 3, height = 4 });
    let point: Shape = .point;
    let present: ?u32 = 3;
    let absent: ?u32 = .none;
    let some := Option(u32).some(3);
    let none := Option(u32).none;
    return .circle(1);
};

// Constants and locals, typed and untyped, exported, mutable, with a clause: R-047, R-050, R-117, R-240.
const CONSTANT := 3;
const CONSTANT_TYPED: u32 = 3;
pub const CONSTANT_EXPORTED := 3;
pub const CONSTANT_EXPORTED_TYPED: u32 = 3;

// not checked yet: P5
const locals := fn() {
    const INSIDE := 4;
    const INSIDE_TYPED: u8 = 4;
    let untyped := 1;
    let typed: u32 = 1;
    let mut open := false;
    let mut counter: u32 = 0;
    let bounded: u32 = 3 requires bounded <= 10;
    let mut health: u32 = 100 requires health <= 100;
    counter += typed + bounded + INSIDE + INSIDE_TYPED;
    health -= counter;
    open = health > 3;
};

// Values taken apart: a tuple, a struct, a new name, the rest, a nested pattern: R-212, R-213.
const Line := struct {
    start: Extent = .{};
    ends: (u32, u32) = (0, 0);
    name: String = "";
};

// not checked yet: P6
const destructured := fn(line: Line, size: Extent, pair: (u32, u32)) -> u32 {
    let (first, second) := pair;
    let (_, last) := pair;
    let ((left, right), below) := (pair, first);
    let .{ width, height } := size;
    let .{ width as wide, height as tall } := size;
    let .{ width as only, .. } := size;
    let .{ width = _, height as kept } := size;
    let .{ start = .{ width as nested, .. }, ends = (low, high), name } := line;
    let named := name;
    let sum := first + second + last + left + right + below + width + height + wide + tall;
    return sum + only + kept + nested + low + high;
};

// A mutable pattern, and a name for the whole beside one: R-212.
// not checked yet: P6
const destructured_mutable := fn(size: Extent, pair: (u32, u32)) -> u32 {
    let mut .{ width as changed, .. } := size;
    let mut (first, second) := pair;
    changed += 1;
    first += 1;
    second += 1;
    return changed + first + second;
};

// not checked yet: P6
const destructured_whole := fn(line: Line) -> u32 {
    let whole @ .{ start = inner @ .{ width, .. }, .. } := line;
    return whole.start.height + inner.height + width;
};

// A pattern that can fail, whose `else` ends the path: R-212.
const destructured_or_else := fn(found: ?u32) -> u32 {
    let .some(value) := found else {
        return 0;
    };
    let .some(again) := found else { return 0; };
    return value + again;
};

// A discarded result: R-064.
// not checked yet: P6
const discarded := fn() {
    _ = destructured_or_else(.none);
};

// Scalar types: R-030, R-043, R-115, R-108, R-106, R-199, R-239.
// not checked yet: P3
const Scalars := struct {
    unsigned_8: u8 = 0;
    unsigned_16: u16 = 0;
    unsigned_32: u32 = 0;
    unsigned_64: u64 = 0;
    unsigned_128: u128 = 0;
    signed_8: s8 = 0;
    signed_16: s16 = 0;
    signed_32: s32 = 0;
    signed_64: s64 = 0;
    signed_128: s128 = 0;
    float_16: f16 = 0;
    float_32: f32 = 0;
    float_64: f64 = 0;
    byte_boolean: b8 = false;
    bit_boolean: b1 = false;
    character: char = 'a';
    text: String = "";
    nothing: void = .{};
};

// Vector and matrix types: R-045.
const Vectors := struct {
    pair: f32x2 = .{ 0, 0 };
    triple: f32x3 = .{ 0, 0, 0 };
    quadruple: s32x4 = .{ 0, 0, 0, 0 };
    widest: u8x64;
    matrix_2: f32x2x2;
    matrix_3: f32x3x3;
    matrix_4: f64x4x4;
};

// Pointer, optional, array, slice, tuple and function types: R-113, R-254, R-034, R-277, R-213, R-050, R-201.
// not checked yet: P5
const Composed := struct {
    pointer: *u32;
    pointer_mutable: *mut u32;
    pointer_pointer: **u32;
    optional: ?u32;
    optional_pointer: ?*u32;
    optional_optional: ??u32;
    array: u32[4];
    array_of_arrays: u8[3][4];
    array_of_groups: (u8[3])[4];
    array_of_pointers: (*u32)[4];
    array_of_options: (?u32)[4];
    pointer_to_array: *u32[4];
    slice: Slice(*u32);
    slice_mutable: Slice(*mut u32);
    tuple: (u32, b8);
    tuple_nested: ((u32, b8), String);
    function: fn(first: u32, second: u32) -> u32;
    function_unnamed: fn(u32, u32) -> u32;
    function_without_result: fn();
    function_c: c_fn(fn(u32) -> u32);
    function_c_optional: ?c_fn(fn(u32) -> u32);
    result: Result(u32, String);
    instance: Pile(u32, 8);
    scoped: io.Writer;
    structure: struct { first: u32; second: u32; };
    choice: union { one; two: u32; };
};

// not yet: P1a
const FunctionOfFunction := struct {
    function: fn(fn(u32) -> u32) -> u32;
};

// The other ways to write an array and a list type: `Array`, `T[_]` and `T[]`: R-277.
const ArrayLong := Array(u32, 4);
// not checked yet: P5
const Listed := struct {
    items: u32[];
};
// not checked yet: P5
const LIST_COUNTED := u32[_].{ 1, 2, 3 };

// Types as values: R-071.
const Alias := u32;
const AliasOfSlice := Slice(*u32);
// not checked yet: P3
const type_values := fn(T: type) -> type {
    return struct { value: T; };
};
// not checked yet: P3
const TypeMade := type_values(u32);

// Structs: empty, with defaults, with a clause, generic, a generic clause and a limit: R-117, R-240, R-051, R-067.
const Empty := struct {};

// not checked yet: P5
const Tank := struct {
    capacity: u32;
    level: u32 = 0;
} requires level <= capacity and (capacity > 0 or level == 0);

// not checked yet: P5
const Pile := struct(T: type, capacity: u64) {
    items: T[capacity] = .{};
    count: u64 = 0;
} requires capacity > 0 and count <= capacity;

// not checked yet: P5
const Nested := struct(T: type) {
    next: ?*Nested(T);
    value: T;
} limit depth 8;

// not checked yet: P5
const NestedKey := struct(T: type) {
    value: T;
} requires T: Addable limit depth 8;

// Unions: a payload, none, an anonymous struct, a stated tag, `@implicit`, generic, without variants: R-211, R-215.
// not checked yet: P6
const Expression := union {
    number: f64;
    negate: *Expression;
    add: struct { left: *Expression; right: *Expression; };
    nothing;
};

// not checked yet: P6
const Tagged := union u8 {
    one;
    two: u32;
};

const Either := union(L: type, R: type) {
    left: L;
    right: R;
};

const Wrapped := union(T: type) {
    @implicit value: T;
    missing;
};

const Never := union {};

// Enums: the smallest type, a stated one, stated values, open: R-037.
const Season := enum {
    spring;
    summer;
    autumn;
    winter;
};

const Level := enum u8 {
    low = 1;
    middle;
    high = 10;
};

const Offset := enum s8 {
    before = -1;
    here = 0;
    after = 1;
};

const Code := enum open u32 {
    fine = 0;
    failed = 1;
};

// Distinct types: over a scalar, a clause, a public conversion, generic, over a struct: R-033, R-044, R-154.
const Meters := distinct f32;
// not checked yet: P5
const Score := distinct u8 requires value <= 10;
const Handle := pub distinct u32;
// not checked yet: P5
const Money := distinct(Currency: type) s64;
// not checked yet: P5
const Bounded := distinct(minimum: u32, maximum: u32) u32 requires minimum <= value and value <= maximum;
// not checked yet: P2
const Box := distinct Extent;
// not checked yet: P5
const Marked := pub distinct(T: type) T;

// not checked yet: P5
const distincts := fn() {
    let length := Meters.(1.5) + Meters.(2);
    let score: Score = 5;
    let handle := Handle.(3);
    let euros := Money(Empty).(250);
    let bounded := Bounded(1, 5).(3);
    let boxed := Box.{ width = 1 };
    let back := f32.(length);
};

// Type constructors with a parameter left open: R-374.
// not checked yet: P5
const FailedWithText := Result(_, String);
// not checked yet: P5
const Quadruple := Array(_, 4);
// not checked yet: P5
const Pairing := Either(_, _);

// `OneOf`, the union of types and of a named list: R-120.
// not checked yet: P6
const Accepted := OneOf(u32, String);
// not checked yet: P6
const AcceptedNamed := OneOf(.{ bytes = Slice(*u8), count = u64 });

// Functions: no result, a result, exported, named results, a clause in a result: R-050, R-319, R-240.
const function_plain := fn() {};
const function_result := fn(first: u32, second: u32) -> u32 {
    return first + second;
};
pub const function_exported := fn() -> u32 {
    return 1;
};
// not checked yet: P7
const function_named_result := fn(value: s32, low: s32, high: s32) -> clamped: s32
requires low <= high and low <= clamped and clamped <= high
{
    if value < low {
        return low;
    }
    return if value > high { high } else { value };
};
// not checked yet: P7
const function_named_results := fn(dividend: u64, divisor: u64) -> (quotient: u64, remainder: u64)
requires divisor > 0 and quotient * divisor + remainder == dividend
{
    return (dividend / divisor, dividend % divisor);
};
// not checked yet: P7
const function_named_payload := fn(port: u32) -> chosen: ?u32
requires chosen > 1024
{
    return port;
};
// not checked yet: P6
const function_type_with_clause := fn() -> (struct { count: u32; } requires count > 0) {
    return .{ count = 1 };
};
const function_void := fn() -> void {
    return;
};
const function_noreturn := fn() -> noreturn {
    loop {}
};

// Parameters: a default, a default that reads one before it, the call site, unnamed, many: R-063, R-064.
// not checked yet: P2
const parameters := fn(first: u32, _: u32, second: u32 = 2, third: u32 = first + second) -> u32 {
    return first + second + third;
};

// not checked yet: P2
const parameter_site := fn(message: String, site: meta.Location = meta.caller()) {
    io.println(f"{site.line}: {message}");
};

const parameters_split := fn(
    first_parameter_with_a_long_name: u32,
    second_parameter_with_a_long_name: u32,
    third_parameter_with_a_long_name: u32,
) -> u32 {
    return first_parameter_with_a_long_name + second_parameter_with_a_long_name + third_parameter_with_a_long_name;
};

// not checked yet: P2
const parameters_given := fn() {
    parameters(1, 2);
    parameters(1, 2, 3);
    parameters(1, 2, 3, 4);
    parameters_split(
        1_000_000 * 2 + 3_000_000 * 4 + 5_000_000 * 6,
        1_000_000 * 2 + 3_000_000 * 4 + 5_000_000 * 6,
        1_000_000 * 2 + 3_000_000 * 4 + 5_000_000 * 6,
    );
};

// not checked yet: P2
const parameter_site_given := fn() {
    parameter_site("here");
};

// Compile time parameters, bound types, a type parameter, clauses over them: R-051, R-084, R-223, R-240.
// not checked yet: P5
const generic_value := fn($count: u64) -> u32[count] {
    return .{};
};

const generic_type := fn(T: type, value: T) -> T {
    return value;
};

const generic_bound := fn(first: $T, second: T) -> T
requires T: Addable
{
    return first + second;
};

// not checked yet: P5
const generic_parts := fn(pile: *Pile($T, $capacity), values: Slice(*T), few: T[$count]) -> u64 {
    return capacity + values.count + count;
};

const generic_shapes := fn(value: $T, other: $U) -> b8
requires T: Integer + Addable and not U: Integer and (T: Addable or T == b8) and meta.size_of(T) > 0
{
    return true;
};

const generic_required := fn(value: $T) -> T
requires meta.require(T != noreturn, "give a type that has a value")
{
    return value;
};

// not checked yet: P5
const generic_default := struct(T: type = u32) {
    value: T;
};

const generic_compared := fn(T: type) -> b8 {
    if T == (fn(value: u32) -> u32) {
        return true;
    }
    return false;
};

// not checked yet: P5
const generic_constructor := fn(value: $M($A)) -> type {
    return A;
};

// not checked yet: P5
const generic_scope := fn($module: scope) -> u64 {
    return meta.declarations(module).count;
};

const generic_function := fn($each: fn(value: u32) -> u32, start: u32) -> u32 {
    return each(start);
};

// A variadic parameter, and its values passed on: R-209.
// not checked yet: P5
const variadic := fn(values: ..$Values) -> u64 {
    return meta.fields(Values).count;
};

// not checked yet: P5
const variadic_passed := fn(label: String, values: ..$Values) -> u64 {
    return variadic(label, ..values);
};

// `limit` clauses: `depth`, `calls`, both, `none`, and one behind `requires`: R-067.
// not checked yet: P5
const limited_depth := fn(count: u32) -> u32
limit depth 32
{
    return if count == 0 { 0 } else { limited_depth(count - 1) };
};

// not checked yet: P9
const limited_calls := fn()
limit calls 1
{};

// not checked yet: P9
const limited_both := fn(count: u32) -> u32
requires count < 32
limit depth 32 and calls 1000
{
    return if count == 0 { 0 } else { limited_both(count - 1) };
};

// not checked yet: P5
const limited_none := fn(count: u32) -> u32
limit none
{
    return if count == 0 { 0 } else { limited_none(count - 1) };
};

// Function literals: whole, captures, no braces as an argument, a value, a field and a result: R-053, R-219, R-221.
const Step := struct {
    function: fn(value: u32) -> u32;
};

// not checked yet: P6
const literals_called := fn(threshold: u32) -> u32 {
    let mut total: u32 = 0;
    let whole := fn(value: u32) -> u32 {
        return value + 1;
    };
    let braceless: fn(value: u32) -> u32 = fn(value) value + 1;
    let stated := fn(value: u32) value + 1;
    let step := Step.{ function = fn(value) value * 2 };
    let parenthesised := (fn(value: u32) value + 3)(4);
    total += generic_function(fn(value) value + 1, 1);
    total += generic_function(fn[threshold](value) value + threshold, 1);
    total += generic_function(
        fn[threshold, mut total](value) {
            total += threshold;
            return value;
        },
        1,
    );
    total += whole(1) + braceless(1) + stated(1) + step.function(1) + parenthesised;
    return total;
};

// not checked yet: P6
const literal_returned := fn() -> fn(value: u32) -> u32 {
    return fn(value) value + 1;
};

// A tail call: R-390.
// not checked yet: P3
const tail_called := fn(count: u64, total: u64) -> u64 {
    if count == 0 {
        return total;
    }
    return tail tail_called(count - 1, total + count);
};
// not checked yet: P3
const Entity.halved := fn(entity: *Entity, count: u64) -> u64 {
    if count == 0 {
        return entity.health;
    }
    return tail entity.halved(count / 2);
};

// Failures passed on, `!` and `?`, alone and in a chain, and defaults: R-034, R-035, R-036.
const failing := fn(count: u32) -> Result(u32, union { empty; too_many: u32; }) {
    if count == 0 {
        return .error(.empty);
    }
    return count;
};

const failures_passed := fn(count: u32) -> Result(u32, union { empty; too_many: u32; }) {
    failing(count)!;
    let first := failing(count)! + failing(count + 1)!;
    return failing(first)!;
};

const absences_passed := fn(found: ?Line) -> ?u64 {
    return found?.name.count;
};

// not checked yet: P5
const failures_dropped := fn() -> u32 {
    return failing(1).or(0);
};

// Attached functions, values and types, called on a value and through the type: R-185.
const Entity := struct {
    health: u32 = 100;
};

const Entity.HEALTH_MAX: u32 = 100;
const Entity.Kind := Heading;
// not checked yet: P5
const Entity.tools := scope {
    pub const LIMIT := 1;
};
const Entity.create := fn() -> Entity {
    return .{ health = Entity.HEALTH_MAX };
};
const Entity.is_alive := fn(entity: *Entity) -> b8 {
    return entity.health > 0;
};
pub const Entity.damage := fn(entity: *mut Entity, amount: u32) {
    entity.health -= amount;
};
// Any word may follow the `.`, a reserved one too: R-257.
const Entity.or := fn(entity: Entity, other: Entity) -> Entity {
    return if entity.is_alive() { entity } else { other };
};
const attached_word := fn(entity: Entity, other: Entity) -> Entity {
    return entity.or(other);
};
const Slice.wounded := fn(entities: Slice(*Entity)) -> u64 {
    return entities.count;
};
const u32.doubled := fn(value: u32) -> u32 {
    return value * 2;
};
// not checked yet: P3
const f32x3.sum := fn(vector: f32x3) -> f32 {
    return vector.x + vector.y + vector.z;
};

const attachments_used := fn() {
    let mut entity := Entity.create();
    entity.damage(10);
    Entity.damage(&mut entity, 10);
    entity.is_alive();
};

// Overloads: R-186.
const spawned := fn(health: u32) -> Entity {
    return .{ health };
};
const spawned := fn(name: String) -> Entity {
    return spawned(10);
};

// Shapes: a field, a function, a constant and an associated type required, a default, one shape in another: R-223.
const Weighted := struct {
    weight: u32;
};

const Measured := struct {} requires Self: Addable;
const Measured.UNIT: u32;
const Measured.Reading: type;
const Measured.measure: fn(value: *Self) -> u32;
// not checked yet: P5
const Measured.convert_all: fn(value: $R) -> Self
requires R: Integer;
// not checked yet: P6
const Measured.is_long := fn(value: *Self) -> b8 {
    return value.measure() > Self.UNIT;
};

const Mapped := struct {};
// not checked yet: P5
const Mapped.map: fn(value: Self($A), $transform: fn(item: A) -> $B) -> Self(B);

// Arithmetic, wrapping, bitwise, shift, comparison and boolean operators, prefix ones: R-116, R-032, R-101.
const operators_arithmetic := fn(first: u32, second: u32) {
    let sum := first + second;
    let difference := first - second;
    let product := first * second;
    let quotient := first / second;
    let remainder := first % second;
};

const operators_wrapping := fn(first: u32, second: u32) {
    let sum := first +% second;
    let difference := first -% second;
    let product := first *% second;
};

const operators_bitwise := fn(first: u32, second: u32) {
    let both := first & second;
    let either := first | second;
    let one := first ^ second;
};

const operators_shift := fn(value: u32) {
    let left := value << 2;
    let right := value >> 2;
};

const operators_comparison := fn(first: u32, second: u32) {
    let equal := first == second;
    let unequal := first != second;
    let less := first < second;
    let less_or_equal := first <= second;
    let greater := first > second;
    let greater_or_equal := first >= second;
};

const operators_boolean := fn(ready: b8, open: b8) {
    let both := ready and open;
    let either := ready or open;
    let neither := not ready;
};

const operators_inverting := fn(bits: u32) -> u32 {
    return ~bits;
};

const operators_prefix := fn(value: s32, bits: u32, pointer: *mut u32) -> s32 {
    let mut place := bits;
    let reading: *u32 = &place;
    let writing: *mut u32 = &mut place;
    *writing = *reading + *pointer;
    *pointer += 1;
    return -value;
};

// Membership, the pattern test and the pipe: R-192, R-212, R-218.
// not checked yet: P5
const operators_membership := fn(value: u32) {
    let contained := value in 1 .. 5;
    let outside := not (value in 1 .. 5);
};

// not checked yet: P6, P5 first
const operators_test := fn(value: u32, found: ?u32) {
    let present := found is .some(_);
    let small := value is 0 ..= 9;
};

// not checked yet: P6
const operators_pipe := fn(value: u32) {
    let called := value |> doubled_twice();
    let compared := value |> doubled_twice() == 4;
    let first := value |> generic_bound(1);
};

const doubled_twice := fn(value: u32) -> u32 {
    return value * 4;
};

// Ranges, each open form: R-278.
// not checked yet: P5
const operators_range := fn(values: Slice(*u32), start: u64, end: u64) {
    let between := values[start .. end];
    let including := values[start ..= end];
    let stored := 0 .. 10;
};
const operators_range_open := fn(values: Slice(*u32), start: u64, end: u64) {
    let from := values[start..];
    let until := values[..end];
    let whole := values[..];
};

// Assignment and each compound one, and what an assignment writes: R-116, R-113, R-278.
const assignments := fn(line: *mut Line, values: Slice(*mut u32), total: *mut u32) {
    let mut bits: u32 = 1;
    bits = 2;
    bits += 3;
    bits -= 1;
    bits *= 4;
    bits /= 2;
    bits %= 7;
    *total = bits;
    line.start.width = 3;
    values[0] = 4;
    line.ends.0 = 5;
};

const assignments_of_bits := fn() {
    let mut bits: u32 = 1;
    bits &= 6;
    bits |= 1;
    bits ^= 3;
    bits <<= 2;
    bits >>= 1;
};

// Precedence: tighter groups first, parentheses where two groups have no order: R-269.
const precedence := fn(first: u32, second: u32, ready: b8) -> b8 {
    let ordered := first + second * 2 == second;
    let shifted := first + second << 1 < 3;
    let masked := (first & 1) == 0;
    let mixed := (ready and first < second) or not ready;
    return ordered or shifted or masked or (mixed == ready);
};

// Fields, indexes and calls in a chain, an index in place: R-257, R-278.
// not checked yet: P6
const chains := fn(grid: *mut u8[3][4], lines: Slice(*Line), found: ?Line) -> u64 {
    grid[1][2] = 3;
    let cell: *u8 = &grid[1][2];
    let written: *mut u8 = &mut grid[1][2];
    return lines[0].name.bytes().count + found.or(lines[0]).name.count;
};

// A member named by a word of the language, and a pipe over several lines: R-122, R-257, R-218.
// not checked yet: P7
const WORD_AS_MEMBER := meta.TrapKind.limit;
// not checked yet: P5
const pipe_over_lines := fn(values: Slice(*u32), threshold: u32) -> u32 {
    return values
        |> iter.filter(fn[threshold](value) value < threshold)
        |> iter.map(fn(value) value * 2)
        |> iter.filter(fn(value) value > 10)
        |> iter.sum();
};

// Operators as values, called by their name: R-192.
const operators_as_values := fn() -> u32 {
    let sum := (_ + _)(u32.(1), 2);
    let less: fn(left: u32, right: u32) -> b8 = (_ < _);
    return sum;
};

// Declaring an operator: attached, free, prefix, postfix, an index, one of two, a write, a membership: R-192, R-278.
const Price := struct {
    cents: s64 = 0;
};
const Board := struct {
    tiles: u8[16] = .{};
};
const Price.(_ + _) := fn(left: Price, right: Price) -> Price {
    return .{ cents = left.cents + right.cents };
};
const Price.(-_) := fn(price: Price) -> Price {
    return .{ cents = -price.cents };
};
const Price.(_!) := fn(price: Price) -> Branch(s64, String) {
    return .proceed(price.cents);
};
const Price.(_?) := fn(price: Price) -> Branch(s64, void) {
    return .proceed(price.cents);
};
const Board.(_[_]) := fn(board: *Board, index: u64) -> u8 {
    return board.tiles[index];
};
const Board.(_[_][_]) := fn(board: *Board, row: u64, column: u64) -> u8 {
    return board.tiles[row * 4 + column];
};
const Board.(_[_] = _) := fn(board: *mut Board, index: u64, tile: u8) {
    board.tiles[index] = tile;
};
const (_ * _) := fn(count: s64, price: Price) -> Price {
    return .{ cents = count * price.cents };
};
// not checked yet: P5
const (_ in _) := fn(value: s64, price: *Price) -> b8 {
    return value == price.cents;
};

// A new symbol, its group from the prelude, a group of its own, a group read through a scope: R-192, R-269.
@precedence(.add)
const (_ <+> _) := fn(left: Price, right: Price) -> Price {
    return left + right;
};

// not checked yet: P5
const GROUPS := meta.precedence_groups(
    .{
        .merge = .{ higher_than = .{ .compare }, lower_than = .{ .add }, associativity = .right },
        .apart = .{ higher_than = .{ .merge }, associativity = .none },
        .chained = .{ associativity = .left },
    },
);

// not checked yet: P5
@precedence(.merge)
const (_ <+$+> _) := fn(left: Price, right: Price) -> Price {
    return left + right;
};

// not checked yet: P5
const groups := scope {
    pub const GROUPS := meta.precedence_groups(.{ .combine = .{} });
};

// not checked yet: P5
@precedence(groups.combine)
const (_ :> _) := fn(left: Price, right: Price) -> Price {
    return left + right;
};

// An operator of words: R-192, R-270.
const (shout _) := fn(price: Price) -> Price {
    return price;
};
const (raise _ by _) := fn(price: Price, cents: s64) -> Price {
    return .{ cents = price.cents + cents };
};

// not checked yet: P5
const operators_used := fn(price: Price) {
    let sum := 3 * price + -price <+> price;
    let contained := 5 in price;
};
const operators_used_postfix := fn(price: Price) -> ?s64 {
    return price?;
};
// not checked yet: P2
const operators_used_index := fn() -> u8 {
    let mut board := Board.{};
    board[3] = 1;
    return board[3] + board[1][2];
};
// not checked yet: P5
const operators_used_group := fn(price: Price) -> Price {
    return price <+$+> price;
};
// not checked yet: P5
const operators_used_group_of_scope := fn(price: Price) -> Price {
    return price :> price;
};
const operators_used_word := fn(price: Price) -> Price {
    return raise (shout price) by 3;
};

// Conversions: declared, implicit, called, as a value: R-044, R-279.
const Feet := distinct f32;
const Meters.(_) := fn(length: Feet) -> Meters {
    let feet: f32 = f32.(length);
    return Meters.(feet * 0.3048);
};
// not checked yet: P2
@implicit
const price_from_cents := fn(cents: s64) -> Price {
    return .{ cents };
};
// not checked yet: P2
const conversions := fn(length: Feet) {
    let called := Meters.(length);
    let as_value := Meters.(_)(length);
};

// The literal hook: R-249, R-280.
const Digits := struct {
    items: u8[4] = .{};
};
// not checked yet: P5
const Digits.(.{ _ }) := fn(literal: meta.Literal) -> meta.Code {
    return meta.storage_literal(Digits, literal);
};

// A type operator of a scope: R-236, R-277.
const Pair := struct(T: type) {
    first: T;
    second: T;
};
// not checked yet: P5
const type.(~_) := fn(T: type) -> type {
    return Pair(T);
};
// not checked yet: P5
const type.(_[]) := fn(T: type) -> type {
    return Pair(T);
};
const Digits.(_ ..) := fn(digits: Digits) -> u8 {
    return digits.items[0];
};

// Blocks: bare, with captures, without any, with a value, labelled: R-066, R-061, R-284.
const blocks := fn(items: Slice(*u32)) -> u32 {
    let mut total: u32 = 0;
    {
        total += 1;
    }
    [items, mut total] {
        total += items[0];
    }
    [] {
        say("sees constants alone");
    }
    let value := {
        let inner := total + 1;
        inner * 2
    };
    let captured := [items] { items[0] + 1 };
    block:check {
        if total > 3 {
            break check;
        }
        total += 1;
    }
    let found: u32 = block:search {
        for item in items {
            if item > 3 {
                break search *item;
            }
        }
        0
    };
    return value + captured + found;
};

// A control form as the last operand of a chain, and in parentheses before an operator and in a head: R-061, R-270.
const forms_as_operands := fn(ready: b8, found: ?u32, count: u32) -> u32 {
    let mut total := count + { count * 2 };
    total += 1 + [count] { count + 1 };
    total = total * 2 + block:search {
        if ready { break search 3; }
        4
    };
    let named := count + switch count { case 0: 1; case _: 2; };
    let chosen := named + if ready { 1 } else if let .some(value) := found { value } else { 0 };
    let both := ready and if count > 1 { ready } else { false };
    if (if ready { both } else { ready }) {
        return chosen;
    }
    return total + (if ready { 1 } else { 2 }) + named;
};

// not checked yet: P7
const marked_block_as_operand := fn(count: u32) -> u32 {
    return count + @trace("operand") { count };
};

// The short `if`, a guard whose one statement leaves, over a condition, a pattern and both: R-270, R-275.
const guards := fn(ready: b8, found: ?u32) -> u32 {
    let mut count: u32 = 0;
    loop limit iterations 8 {
        count += 1;
        if count == 2: continue;
        if count > 4: break;
    }
    if not ready: return 0;
    if let .some(value) := found: return value;
    if count > 4 and let .none := found: return count;
    if let .some(value) := found and value > 3: return value;
    return 1;
};

// Padding inside names, so that they line up; both spellings are one name: R-122.
const padded_names := fn(position_x: u32) -> u32 {
    let distance_x := position_x + 1;
    let size\    _x: u32 = 2;
    return distance\ _x + size_x;
};

// `if` as a statement and as a value, `else if`, and with patterns and conditions in any order: R-061, R-276.
// not checked yet: P6
const conditions := fn(ready: b8, found: ?u32, other: ?u32) -> u32 {
    if ready {
        return 1;
    }
    if ready {
        say("ready");
    } else {
        say("waiting");
    }
    if ready { say("one"); }
    if ready { say("one"); } else if found is .some(3) { say("two"); } else { say("three"); }
    if let .some(value) := found {
        return value;
    }
    if let .some(value) := found {
        return value;
    } else if let .some(value) := other {
        return value;
    } else {
        say("none");
    }
    if let .some(value) := found and value > 3 {
        return value;
    }
    if let .some(value) := found and value > 3 {
        return value;
    } else {
        say("small");
    }
    if ready and let .some(value) := found {
        return value;
    }
    if ready and let .some(value) := found and let .some(next) := other and next > value {
        return next;
    } else {
        say("no pair");
    }
    return if ready { 1 } else if let .some(value) := found { value } else { 0 };
};

// `loop`, bare, with a bound, with none, labelled: R-267, R-067, R-284.
const loops := fn(count_max: u32) {
    let mut count: u32 = 0;
    loop {
        count += 1;
        if count > 3 {
            break;
        }
        continue;
    }
    loop limit iterations 8 {
        break;
    }
    loop limit none {
        break;
    }
    loop:outer {
        loop:inner limit iterations 8 {
            if count > 3 {
                break outer;
            }
            continue inner;
        }
    }
};

// `while`, with a bound, none, a pattern, a condition behind it, a label, and each of them together: R-275, R-230.
const whiles := fn(walk: *mut SliceWalk(*u32), ready: b8) {
    let mut left: u32 = 10;
    while left > 8 {
        left -= 1;
    }
    while left > 7 limit iterations 10 {
        left -= 1;
    }
    while left > 6 limit none {
        left -= 1;
    }
    while let .some(item) := walk.next() {
        left += *item;
    }
    while let .some(item) := walk.next() limit iterations 10 {
        left += *item;
    }
    while let .some(item) := walk.next() and *item > 3 {
        left += *item;
    }
    while let .some(item) := walk.next() and *item > 3 limit iterations 10 {
        left += *item;
    }
    while ready and let .some(item) := walk.next() {
        left += *item;
    }
    while ready and let .some(item) := walk.next() limit iterations 10 {
        left += *item;
    }
    while:retry left > 5 {
        break retry;
    }
    while:retry left > 5 limit iterations 10 {
        continue retry;
    }
    while:jobs let .some(item) := walk.next() {
        break jobs;
    }
    while:jobs let .some(item) := walk.next() limit iterations 10 {
        break jobs;
    }
    while:jobs let .some(item) := walk.next() and *item > 3 {
        break jobs;
    }
    while:jobs let .some(item) := walk.next() and *item > 3 limit iterations 10 {
        break jobs;
    }
    while:both ready and let .some(item) := walk.next() {
        break both;
    }
    while:both ready and let .some(item) := walk.next() limit iterations 10 {
        break both;
    }
};

// `for` over a range, a slice, an array written to, no name, a pattern, a label, the name as a label: R-059, R-230.
// not checked yet: P6, P3 first
const fors := fn(items: Slice(*u32), grid: u8[3][4], lines: Slice(*Line)) {
    let mut values := u32[3].{ 1, 2, 3 };
    for index in 0 .. 3 {
        say("again");
    }
    for index in 0 ..= 3 {
        say("again");
    }
    for item in items {
        if item > 3 {
            continue;
        }
        break;
    }
    for value in &mut values {
        *value *= 2;
    }
    for _ in 0 .. 3 {
        say("again");
    }
    for (place, value) in items |> iter.enumerate() {
        say("pair");
    }
    for .{ name, .. } in lines {
        say(name);
    }
    for:outer _ in 0 .. 3 {
        for:inner _ in 0 .. 3 {
            continue outer;
        }
    }
    for row in grid {
        for cell in row {
            if cell == 1 {
                break row;
            }
            continue row;
        }
    }
    for item in items { say("on one line"); }
};

// A branch whose value is untyped, beside a typed one: R-061, R-261.
const branches_joined := fn(size: u32, ready: b8) -> u32 {
    let joined := if ready { size } else { 1 };
    return joined;
};

// The variable of a range of untyped integers takes the type of its first use: R-261.
// not checked yet: P1a
const range_typed := fn() -> u32 {
    let mut sum: u32 = 0;
    for index in 0 .. 4 {
        sum += index;
    }
    return sum;
};

// A last arm that is a bare name, over an integer: R-046.
// not checked yet: P1a
const arm_name_last := fn(value: u32) -> u32 {
    return switch value {
        case 0: 1;
        case other: other;
    };
};

// Members named by reserved words: R-122.
// not yet: P1a
const ReservedMembers := struct {
    limit: u32 = 0;
    case: u32 = 0;
};
// not yet: P1a
const ReservedValues := enum {
    limit;
    tail;
};

// A string literal inside a hole: R-281.
// not yet: P1b
const hole_with_text := fn(ready: b8) -> String {
    return f"{if ready { "yes" } else { "no" }}";
};

// A label on a form the program declares: R-230.
const (attempt _ {_}) := fn(count: u32, $body: meta.LoopBody) -> meta.Code {
    return quote { while $count > 0 limit none { $body; } };
};
// not yet: P1b
const (attempt:_ _ {_}) := fn($label: meta.Code, count: u32, $body: meta.LoopBody) -> meta.Code {
    return quote { while:$label $count > 0 limit none { $body; } };
};
// not yet: P1b
const attempts := fn() {
    attempt:upload 3 {
        break upload;
    }
};

// Arms spliced into a `switch`: R-255.
// not yet: P5
const arms_spliced := fn(value: u32, $arms: meta.Code) -> meta.Code {
    return quote {
        switch $value { $arms }
    };
};

// `unroll for` with a label: R-230, R-275.
// not checked yet: P5
const unrolled_labelled := fn(line: *Line) {
    unroll for:fields field in meta.fields(Line) {
        break fields;
    }
};

// `unroll for`: R-075, R-275.
// not checked yet: P5
const unrolled := fn(line: *Line) {
    unroll for field in meta.fields(Line) {
        say(field.name);
    }
    unroll for value in (1, "two", true) {
        io.print_fields("value", .{ value });
    }
};

// `defer`, a call, a discarded result, a block, on a failure, on a success: R-056.
// not checked yet: P6
const deferred := fn(entity: *mut Entity) -> Result(void, union { empty; too_many: u32; }) {
    defer entity.damage(1);
    defer _ = failing(1);
    defer {
        entity.damage(1);
        entity.damage(2);
    }
    defer(.error) entity.damage(3);
    defer(.success) entity.damage(4);
    defer(.error) {
        entity.damage(5);
        entity.damage(6);
    }
    failing(1)!;
};

// `with`, `assert`, `todo`, `unreachable` and `unimplemented`: R-200, R-121, R-216.
// not checked yet: P7
const statements_of_the_prelude := fn(memory: *mut arena.Arena, count: u32) -> u32 {
    with context.allocator = memory {
        say("in the arena");
    }
    assert count < 10;
    if count == 1 {
        todo;
    }
    if count == 2 {
        unreachable("no count is two");
    }
    if count == 3 {
        unimplemented("three");
    }
    if count == 4 {
        todo("later");
    }
    if count == 5 {
        unreachable;
    }
    if count == 6 {
        unimplemented;
    }
    return todo;
};

// The bodies of an arm: an expression, a statement, a block, nothing, and a `switch` as a statement: R-046.
const arm_bodies := fn(value: u32) {
    switch value {
        case 0: say("an expression");
        case 1: return;
        case 2: {
            say("a block");
            say("of two");
        };
        case 3: { say("a block on one line"); };
        case _: {};
    }
};

// A `switch` as a value, an arm's value, a block's value, one inside another: R-046, R-061.
const arm_values := fn(value: u32, ready: b8) -> String {
    let named := switch value {
        case 0: "none";
        case _: "some";
    };
    return switch value {
        case 0: named;
        case 1: {
            say("one");
            "one"
        };
        case 2: switch ready {
            case true: "ready";
            case false: "waiting";
        };
        case _: if ready { "many" } else { "more" };
    };
};

// Literal patterns: integers, characters, strings, booleans, a negative one: R-212, R-111.
const pattern_integers := fn(value: s32) -> String {
    return switch value {
        case -1: "negative";
        case 0: "decimal";
        case 0x10: "hexadecimal";
        case _: "other";
    };
};

// not checked yet: P6
const pattern_characters := fn(value: char) -> String {
    return switch value {
        case 'a': "plain";
        case '\n': "escape";
        case _: "other";
    };
};

const pattern_strings := fn(value: String) -> String {
    return switch value {
        case "one": "first";
        case _: "other";
    };
};

// Constants and ranges, each with an end left out or in: R-212, R-278.
// not checked yet: P6
const pattern_ranges := fn(value: u32, character: char) -> String {
    let letter := switch character {
        case 'a' ..= 'z': "small";
        case _: "other";
    };
    return switch value {
        case CONSTANT: letter;
        case 5 .. 10: "up to an end";
        case 10 ..= CONSTANT_LAST: "with its end";
        case _: "other";
    };
};
const CONSTANT_LAST := 20;

// A name, and a name for the whole beside a pattern: R-212.
const pattern_names := fn(value: u32) -> u32 {
    return switch value {
        case 0: 1;
        case bound: bound;
        case _: 0;
    };
};

const pattern_whole := fn(shape: Shape) -> Shape {
    return switch shape {
        case whole @ .circle(radius): if radius > 1 { whole } else { .point };
        case whole @ .rectangle: whole;
        case .point: .point;
    };
};

const pattern_whole_inside := fn(found: ?Shape) -> ?Shape {
    return switch found {
        case .some(whole @ .circle(_)): whole;
        case .some(_), .none: .none;
    };
};

// not checked yet: P6
const pattern_whole_struct := fn(found: ?Shape) -> ?Shape {
    return switch found {
        case .some(whole @ .circle(_)): whole;
        case .some(whole @ .rectangle(inner @ .{ width = 3, .. })): if inner.height > 1 { whole } else { .none };
        case .some(_), .none: .none;
    };
};

// not checked yet: P6
const pattern_whole_range := fn(value: u32) -> u32 {
    return switch value {
        case small @ 0 .. 10: small;
        case edge @ 10, edge @ 20: edge;
        case _: 0;
    };
};

// Enum values, variants, with and without a payload, several patterns in one arm: R-212, R-046.
const pattern_variants := fn(shape: Shape, season: Season) -> String {
    let half := switch season {
        case .spring, .summer: "first";
        case .autumn: "third";
        case .winter: "last";
    };
    return switch shape {
        case .circle(_): half;
        case .rectangle: "a payload left out";
        case .point: "none";
    };
};

const pattern_alternatives := fn(found: Either(u32, u32)) -> u32 {
    return switch found {
        case .left(value), .right(value): value;
    };
};

// Struct patterns: each field, a new name, a pattern inside, the rest: R-212.
// not checked yet: P6
const pattern_structs := fn(line: Line, size: Extent) -> u32 {
    let area: u32 = switch size {
        case .{ width = 0, height }: height;
        case .{ width as wide, height = 0 }: wide;
        case .{ width = 1 .. 5, height = _ }: 1;
        case .{ width = CONSTANT, .. }: 2;
        case .{ width, height }: width * height;
    };
    return switch line {
        case .{ start = .{ width, .. }, ends = (first, last), .. } if first < last: width + first;
        case .{ start = whole @ .{ width = 3, .. }, .. }: whole.height;
        case .{ .. }: area;
    };
};

// Tuple patterns: R-213.
const pattern_tuples := fn(pair: (u32, ?u32)) -> u32 {
    return switch pair {
        case (0, _): 0;
        case (first, .some(second)): first + second;
        case (first, .none): first;
    };
};

// Guards: a condition, a pattern, both, behind several patterns: R-276.
const pattern_guards := fn(value: u32, found: ?u32, ready: b8) -> u32 {
    return switch value {
        case 0 if ready: 1;
        case 0, 1 if ready and value > 0: 2;
        case bound if let .some(inner) := found: bound + inner;
        case bound if bound > 3 and let .some(inner) := found and inner > bound: inner;
        case bound if (ready or bound > 5): bound;
        case _: 0;
    };
};

// A `switch` through a pointer, on a value read through one, on a tuple built in place: R-212.
// not checked yet: P6
const pattern_pointers := fn(shape: *mut Shape, expression: *Expression) -> f64 {
    switch shape {
        case .circle(radius): *radius *= 2;
        case .rectangle(size): size.width *= 2;
        case .point: {};
    }
    let mut local: Shape = .point;
    switch &mut local {
        case .circle(radius): *radius += 1;
        case _: {};
    }
    let both := switch (1, true) {
        case (1, true): 1;
        case _: 0;
    };
    return switch *expression {
        case .number(value): value;
        case .negate(inner): -pattern_pointers(shape, inner);
        case .add(.{ left, right }): pattern_pointers(shape, left) + pattern_pointers(shape, right);
        case .nothing: both;
    };
};

// An arm that leaves the loop around the `switch`: R-046, R-059.
const pattern_in_loops := fn(items: Slice(*u32)) {
    for item in items {
        switch *item {
            case 0: continue;
            case 1: break;
            case 2: continue item;
            case _: say("on");
        }
    }
};

// Templates: a block, several words, a lazy operand, a pattern, a loop with its label and its bound: R-268, R-271.
const (repeat _ {_}) := fn(count: u32, $body: meta.LoopBody) -> meta.Code {
    return quote {
        let mut left := $count;
        while left > 0 limit none {
            left -= 1;
            $body;
        }
    };
};

const (either _ {_} otherwise {_}) := fn(condition: b8, $then: meta.Code, $other: meta.Code) -> meta.Code {
    return quote { if $condition { $then } else { $other } };
};

const (given _ into _ {_}) := fn(value: $T, $binding: meta.Pattern, $body: meta.Code) -> meta.Code {
    return quote {
        switch $value {
            case $binding: $body;
            case _: {};
        }
    };
};

const (unpacked _ into _ {_}) := fn(value: $T, $binding: meta.Pattern, $body: meta.Code) -> meta.Code {
    return quote { if let $binding := $value { $body } };
};

const loop_labelled := fn($label: meta.Code, $body: meta.LoopBody) -> meta.Code {
    return quote { loop:$label limit none { $body; } };
};

const (again _ limit _ {_}) := fn($condition: meta.Code, $bound: meta.Limit, $body: meta.LoopBody) -> meta.Code {
    return quote {
        loop limit $bound {
            if not $condition {
                break;
            }
            $body;
        }
    };
};

const (attempt _ limit _ otherwise _) := fn($value: meta.Code, $bound: meta.Limit, $other: meta.Code) -> meta.Code {
    return quote {
        block:tried {
            loop limit $bound {
                if let .some(reading) := $value {
                    break tried reading;
                }
                break tried $other;
            }
        }
    };
};

@precedence(.or)
const (_ ||| _) := fn(left: ?$T, $right: meta.Code) -> meta.Code {
    return quote { if let .some(value) := $left { value } else { $right } };
};

// not checked yet: P1b
const templates_used := fn(found: ?u32) -> u32 {
    let mut count: u32 = 0;
    repeat 3 {
        count += 1;
    }
    either count > 3 { say("many"); } otherwise { say("few"); }
    unpacked found into .some(value) { count += value; }
    again count > 5 limit iterations 10 { count -= 1; }
    count = attempt found limit iterations 3 otherwise count;
    return found ||| count;
};

// Macros: an expression with its source, code in a `quote`, a hole in a literal, code built by parts: R-251, R-255.
// not checked yet: P5, P2 first
const checked := fn(condition: meta.Expression, site: meta.Location = meta.caller()) {
    if not meta.value(b8, condition) {
        io.println(f"{site.line}: {meta.source(condition)}");
    }
};

const twice := fn($body: meta.Code) -> meta.Code {
    return quote {
        $body;
        $body;
    };
};

// not checked yet: P5
const labelled := fn($label: String, $body: meta.Code) -> meta.Code {
    return quote {
        say(f"{$label}");
        $body;
    };
};

const spliced := fn($name: meta.Code, $Type: meta.Code, $value: meta.Code) -> meta.Code {
    return quote { let $name: $Type = $value; };
};

// not yet: P5
const arms_listed := fn() -> meta.Code {
    let mut code := meta.Code.empty(.arms);
    code.append(quote { case 0: "none"; });
    return code;
};

// not checked yet: P5
const names_listed := fn($T: type) -> meta.Code {
    let mut code := meta.Code.empty(.statements);
    for field in meta.fields(T) {
        code.append(quote { say($field.name); });
    }
    return code;
};

// not checked yet: P5
const macros_used := fn(count: u32) {
    checked(count > 3);
    twice(say("again"));
    labelled("label", say("body"));
    names_listed(Line);
};

// Scopes and types built by code: R-243, R-252.
// not checked yet: P5
const scope_made := meta.scope_make(.{ ("LOW", 3), ("Index", u32) });
// not checked yet: P10
const StructMade := meta.struct_make(meta.fields(Line));

// Tags: a struct value, a constant, a call, one with every default, several, on every place that takes one: R-073.
const Bounds := struct {
    minimum: f32 = 0;
    maximum: f32 = 1;
};
const TIGHT := Bounds.{ minimum = 0.4, maximum = 0.6 };
// not checked yet: P2
const bounded_by := fn(maximum: f32 = 1) -> Bounds {
    return .{ maximum };
};

#Bounds.{ minimum = 0, maximum = 1 }
const tagged_literal := 1;
#TIGHT
const tagged_constant := 1;
// not checked yet: P5
#bounded_by(2)
const tagged_call := 1;
// not checked yet: P5
#bounded_by
const tagged_function := 1;
#Bounds
const tagged_struct := 1;
#TIGHT
#Bounds
const tagged_twice := 1;

const TaggedParts := struct {
    #Bounds.{ minimum = 0, maximum = 1 }
    volume: f32 = 0.8;
};
const TaggedVariants := union {
    #Bounds
    loud: f32;
    quiet;
};
const tagged_signature := fn(#Bounds volume: f32) -> #Bounds f32 {
    return volume;
};

// A tag type with a key, and a declaration that only its tag reaches: R-064, R-175.
// not checked yet: P5
const Command := struct {
    #tag.Key
    name: String;
};
// not checked yet: P6
#Command.{ name = "quit" }
const _ := fn() {
    say("quit");
};

// The tags of the prelude: R-391, R-433.
// not checked yet: P5
#pure
const tagged_pure := fn(value: u32) -> u32 {
    return value + 1;
};
// not checked yet: P9
#realtime
const tagged_realtime := fn(value: u32) -> u32 {
    return value + 1;
};

// A field that is never shown: R-208.
const .{ secret } := scope "std/text";
const Account := struct {
    #secret
    token: String = "";
};

// Marks on types: R-232, R-133, R-250, R-041, R-330, R-237, R-233.
// not checked yet: P3
@align(64)
const MarkedAligned := struct {
    count: u32 = 0;
};
// not checked yet: P3
@layout(.packed)
const MarkedPacked := struct {
    small: u8 = 0;
    wide: u64 = 0;
};
@opaque
pub const MarkedOpaque := struct {
    count: u32 = 0;
};
// not checked yet: P9
@synchronizes
const MarkedSynchronizes := struct {
    count: u32 = 0;
};
// not checked yet: P9
@link_sized
const MarkedLinkSized := struct {
    count: u32 = 0;
};
@niche(0)
const MarkedNiche := distinct u32;
// not checked yet: P6
@not(Equatable)
const MarkedNot := struct {
    count: u32 = 0;
};
@serialized
const MarkedSerialized := enum u8 {
    idle = 0;
    running = 1;
};
// not checked yet: P3
const MarkedField := struct {
    @align(16)
    count: u32 = 0;
};

// Marks on functions: R-064, R-233, R-193, R-073, R-134, R-181, R-180, R-273.
// not checked yet: P6
@must_use
const marked_must_use := fn() -> u32 {
    return 1;
};
// not checked yet: P7
@deprecated("use marked_must_use")
const marked_deprecated := fn() {};
// not checked yet: P6
@allocates
const marked_allocates := fn() {};
// not checked yet: P5
@inline
const marked_inline := fn() {};
// not checked yet: P7
@trace(false)
const marked_untraced := fn() {};
// not checked yet: P7
@trace("bytes read", .{ bytes = count })
const marked_traced := fn(count: u64) {};
// not checked yet: P8
@section(".text.boot")
const marked_section := fn() {};
// not checked yet: P8
@naked
const marked_naked := fn() {
    asm(.x86_64) { "ret" }
};
// not checked yet: P8
@naked
@interrupt
const marked_interrupt := fn() {
    asm(.x86_64) { "iretq" }
};
@debug_info(.inline)
const marked_debug_inline := fn($body: meta.Code) -> meta.Code {
    return quote { $body; };
};
@debug_info(.collapse)
const marked_debug_collapse := fn($body: meta.Code) -> meta.Code {
    return quote { $body; };
};

// The crash handler and a check of the program: R-121, R-246.
// not checked yet: P7
@crash_handler
const crashed := fn(trap: *meta.Trap) -> noreturn {
    this_process.exit(101);
};
// not checked yet: P5
@check
const program_checked := fn(checked_program: *meta.Program) -> Slice(*meta.Diagnostic) {
    return .{};
};

// Context fields, and code around `main`: R-200.
// not checked yet: P5
#context.State
const State := struct {
    clicks: u32 = 0;
};
// not checked yet: P5
#context.Field.{ name = "counters" }
const Counters := struct {
    frames: u64 = 0;
};
// not checked yet: P7
#program.Startup
const started := fn() {
    context.counters.frames = 0;
};
// not checked yet: P7
#program.Shutdown
const stopped := fn() {
    context.state.clicks = 0;
};

// The release of a resource: R-318.
const Socket := struct {
    handle: u32;
};
// not checked yet: P9
#resource.Release
const Socket.close := fn(socket: *mut Socket) {
    socket.handle = 0;
};

// Trace spans around a block: R-134.
// not checked yet: P7
const traced := fn(count: u64) {
    @trace("sum") {
        say("inside");
    }
    @trace("read", .{ bytes = count }) {
        say("inside");
    }
};

// Assembly: no operands, inputs, outputs, both, what else it changes, an extension, lines: R-241.
// not checked yet: P8
const assembled := fn(counter: u64) -> u64 {
    asm(.x86_64) { "pause" }
    asm(.x86_64)[clobber memory] { "mfence" }
    let one := asm(.x86_64)[out ticks: u64 = rax, clobber rdx] { "rdtsc" };
    let (low, high) := asm(.x86_64)[in rcx = counter, out low: u32 = eax, out high: u32 = edx] { "rdpmc" };
    let lines := asm(.x86_64)[in rdi = counter, out copy: u64 = rax] {
        "mov rax, rdi
        add rax, 1"
    };
    return one + lines + low + high;
};
// not yet: P8
const assembled_in_place := fn(counter: u64) -> u64 {
    return asm(.x86_64)[inout total: u64 = rax = counter + 1] { "inc rax" };
};
// not checked yet: P8
const assembled_vector := fn() {
    asm(.riscv64, .{ .v }) { "vsetvli t0, a0, e8" }
};

// C: an import, one with a symbol, with further arguments, its types, an export, a layout: R-057, R-058, R-201, R-304.
@c_import(.{ library = "c" })
const getenv: fn(name: *u8) -> ?*u8;
@c_import(.{ library = "c", symbol = "strlen" })
const c_string_length: fn(bytes: *u8) -> u64;
@c_import(.{ library = "c", variadic = true })
const printf: fn(format: *u8) -> c_int;
@c_import(.{ library = "c" })
const atexit: fn(function: c_fn(fn())) -> c_int;
// not checked yet: P5
#pure(.{ trusted = true })
@c_import(.{ library = "c" })
const labs: fn(value: c_long) -> c_long;

@c_layout
pub const Version := struct {
    major: u16 = 0;
    minor: u16 = 0;
};
// not checked yet: P8
@c_export("exposition_version")
pub const version_get := fn() -> Version {
    return .{ major = 0, minor = 1 };
};
// not checked yet: P8
@c_export("exposition_exit")
const version_forget := fn() {};

// not checked yet: P8
const c_used := fn() {
    printf("%d %d\n", 3, 4);
    if let .some(home) := getenv("HOME") {
        c_string_length(home);
    }
    labs(-3);
};
// not checked yet: P8
const c_used_callback := fn() {
    atexit(version_forget);
};

// Tests: bare, with a trap, with cases and a seed, benchmarks, invariants: R-131, R-166, R-135, R-259.
// not checked yet: P7
#test
const test_plain := fn() {
    assert 1 + 1 == 2;
};
#test
const test_failing := fn() -> Result(void, union { empty; too_many: u32; }) {
    failing(1)!;
};
// not checked yet: P7
#test
#traps(.bounds)
const test_traps := fn() {
    let values := u32[2].{ 1, 2 };
    let index: u64 = 2;
    let value := values[index];
};
// not checked yet: P7
#test(.{ cases = 2000, seed = 0x6D61 })
const test_property := fn(first: u32, items: u8[4]) {
    assert first >= 0;
};
const benchmark := scope "std/bench";
// not checked yet: P7
#bench
const bench_loop := fn(run: *mut benchmark.Run) {
    for _ in run.iterations() {
        benchmark.keep(1);
    }
};
// not checked yet: P7
#invariant
const invariant_plain := fn() {
    assert context.state.clicks < 100;
};
// not checked yet: P7
#invariant(.{ every = 60 })
const invariant_rare := fn() {
    assert context.state.clicks < 100;
};

// Shaders: a layout, a vertex, a fragment and a compute entry, each mark of the GPU library: R-091, R-092.
const gpu := scope "std/gpu";
// not checked yet: P10
@gpu.layout(.std140)
const Camera := struct {
    view_projection: f32x4x4;
};
// not checked yet: P10
@gpu.layout(.std430)
const Particle := struct {
    position: f32x3;
    age: f32;
};
const VertexOut := struct {
    @gpu.position
    position: f32x4;
    color: f32x4;
};
const FragmentOut := struct {
    @gpu.target(0)
    color: f32x4;
    @gpu.target(1)
    normal: f32x4;
};
// not checked yet: P10
@shader(.vertex)
const shader_vertex := fn(
    @gpu.vertex_index index: u32,
    @gpu.instance_index instance: u32,
    @gpu.uniform(0) camera: *Camera,
) -> VertexOut {
    return .{ position = camera.view_projection * f32x4.{ 0, 0, 0, 1 }, color = .{ 1, 1, 1, 1 } };
};
// not checked yet: P10
@shader(.fragment)
const shader_fragment := fn(input: VertexOut, @gpu.sampler(0) albedo: gpu.Texture2D(f32x4)) -> FragmentOut {
    return .{ color = albedo.sample(input.color.xy), normal = input.color };
};
// not checked yet: P10
@shader(.compute)
@gpu.workgroup(64)
const shader_compute := fn(
    @gpu.invocation place: u32x3,
    @gpu.local_invocation cell: u32x3,
    @gpu.shared cells: *mut u32[64],
    @gpu.storage(0) particles: Slice(*mut Particle),
    @gpu.texture(0) source: gpu.Texture2D(f32),
    @gpu.texture(0, .rgba16_float) image: *mut gpu.Texture2D(f32x4),
) {
    cells[cell.x] = place.x;
    particles[place.x].age += source.load(place.xy);
    image.store(place.xy, .{ 0, 0, 0, 1 });
};
@shader(.fragment)
const shader_fragment_plain := fn(input: VertexOut) -> @gpu.target(0) f32x4 {
    return input.color;
};
// not checked yet: P10
const SHADER_VERTEX := gpu.spirv(shader_vertex);

// The entry of the program: R-003.
// not checked yet: P6
const main := fn() -> Result(void, error.Error) {
    imports_used();
};
