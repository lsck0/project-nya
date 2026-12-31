//! `meta.zero`, `meta.default`, `.{}` and `meta.bytes`, R-117, R-331, natively.

use super::source_run;

const VALUES: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Config := struct {
    width: u32 = 7;
    name: String = "wide";
    lanes: f32x4 = .{ 1, 2, 3, 4 };
};

const Zeroed := struct {
    width: u32 = 7;
    lanes: f32x4 = .{ 1, 2, 3, 4 };
};

const Plain := struct {
    left: u32;
    right: u16[2];
};

const Holder := struct {
    items: Config[3] = .{};
    absent: ?u32 = .none;
    big: u64[100] = .{};
};

const show := fn(holds: b8, name: String) {
    if not holds { io.println("WRONG"); }
    io.println(name);
};

const is_some := fn(value: ?u32) -> b8 {
    return switch value {
        case .some(_): { true };
        case .none: { false };
    };
};

const main := fn() {
    let number: u32 = meta.zero(u32);
    let zeroed := meta.zero(Zeroed[2]);
    show(number == 0 and zeroed[1].width == 0 and zeroed[1].lanes == .{ 0, 0, 0, 0 }, "zeros");
    let holder: Holder = .{};
    show(holder.items[2].width == 7 and holder.items[2].lanes.w == 4 and holder.items[1].name.count == 4, "repeated");
    show(not is_some(holder.absent) and holder.big[99] == 0, "defaults");
    let present: ?u32 = .{};
    show(is_some(present) and not is_some(meta.default(?u32)), "optional");
    let large := meta.zero(u16[1000]);
    show(large[0] == 0 and large[999] == 0, "large");
    let mut plain: Plain = .{ left = 0x01020304, right = .{ 5, 6 } };
    let bytes := meta.bytes_mut(&mut plain);
    show(bytes.count == 8 and bytes[0] == 4 and bytes[3] == 1 and bytes[6] == 6, "bytes");
    bytes[7] = 1;
    show(plain.right[1] == 262, "written");
    show(meta.size_of(Plain) == 8 and meta.align_of(Plain) == 4 and meta.size_of(f32x3) == 16, "layout");
    let nothing: void = meta.zero(void);
    let text: String = meta.default(String);
    show(text.count == 0, "empty text");
    let slices: Slice(*u32)[2] = .{};
    show(slices[1].count == 0 and meta.default(Slice(*mut u8)).count == 0, "empty slices");
};
"#;

#[test]
fn zeros_defaults_and_bytes_hold_what_their_types_say() {
    let run = source_run("values", VALUES.as_bytes());
    let lines: Vec<&str> = run.stdout.lines().collect();
    let first = ["zeros", "repeated", "defaults", "optional", "large", "bytes", "written", "layout"];
    let expected = [&first[..], &["empty text", "empty slices"]].concat();
    assert_eq!((run.code, lines), (0, expected), "{}", run.stderr);
}

const TAGS: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const NUMBER: u32 = 5;
const PRESENT: ?u32 = 7;
const ABSENT: ?u32 = .none;
const POINTED: ?*u32 = &NUMBER;
const LOST: ?*u32 = .none;

const show := fn(holds: b8, name: String) {
    if not holds { io.println("WRONG"); }
    io.println(name);
};

@c_import const memcmp: fn(left: *?u32, right: *u8, count: u64) -> c_int;

const has_tag := fn(value: *?u32, tag: u8) -> b8 { return memcmp(value, &tag, 1) == 0; };

const reads := fn(value: ?*u32) -> u32 {
    return switch value {
        case .none: { 0 };
        case .some(pointer): { *pointer };
    };
};

const READ: u32 = reads(&NUMBER) + 10 * reads(.none);

const main := fn() {
    let present: ?u32 = .some(7);
    let absent: ?u32 = .none;
    show(has_tag(&present, 0) and has_tag(&absent, 1), "built");
    show(has_tag(&PRESENT, 0) and has_tag(&ABSENT, 1), "constant");
    show(meta.size_of(?*u32) == 8 and reads(POINTED) == 5 and reads(LOST) == 0, "a pointer");
    show(READ == 5, "a pointer while compiling");
};
"#;

/// `some` stands first and has tag 0, so zero bytes never read as `.none`, and the null address of a `?*T` is `none`.
#[test]
fn some_has_tag_zero_and_the_null_address_is_none() {
    let run = source_run("option_tags", TAGS.as_bytes());
    let expected = "built\nconstant\na pointer\na pointer while compiling\n";
    assert_eq!((run.code, run.stdout.as_str()), (0, expected), "{}", run.stderr);
}
