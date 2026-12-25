//! Paths as text. Nothing here asks the disk, and every result is written with `/`, which Windows reads as well as `\`.
scope path;

const arena := scope "std/arena";
const build := scope "std/build";
const list := scope "std/list";
const text := scope "std/text";

pub const SEPARATOR := "/";

const SLASH: u8 = 47;
const BACKSLASH: u8 = 92;
const COLON: u8 = 58;
const DOT: u8 = 46;

/// A backslash is an ordinary character of a name everywhere but on Windows.
const is_separator := fn(byte: u8) -> b8 {
    return byte == SLASH or (byte == BACKSLASH and build.target.os == .windows);
};

/// `C:` in front of a path, which only Windows reads as a drive.
const has_drive := fn(path: String) -> b8 {
    if build.target.os != .windows or path.count < 2 {
        return false;
    }
    let bytes := path.bytes();
    // Setting this bit makes an ASCII letter small and moves nothing else into `a` to `z`.
    let letter := bytes[0] | 32;
    return letter >= 97 and letter <= 122 and bytes[1] == COLON;
};

/// `//server/share`, which only Windows reads as a place on another machine.
const is_share := fn(path: String) -> b8 {
    if build.target.os != .windows or path.count < 3 {
        return false;
    }
    let bytes := path.bytes();
    return is_separator(bytes[0]) and is_separator(bytes[1]) and not is_separator(bytes[2]);
};

/// `C:` alone is relative, to where that drive stands.
pub const is_absolute := fn(path: String) -> b8 {
    let bytes := path.bytes();
    if bytes.count > 0 and is_separator(bytes[0]) {
        return true;
    }
    return has_drive(path) and bytes.count > 2 and is_separator(bytes[2]);
};

/// The part of an absolute path that no directory can be made of, a view: `/`, `C:/` or `//server/share`. Empty for a
/// relative one.
pub const root := fn(path: String) -> String {
    if not is_absolute(path) {
        return "";
    }
    if not is_share(path) {
        let count: u64 = if has_drive(path) { 3 } else { 1 };
        return path[..count];
    }
    let bytes := path.bytes();
    let mut part_count: u64 = 0;
    for position in 2 .. bytes.count {
        if is_separator(bytes[position]) {
            part_count += 1;
            if part_count == 2 {
                return path[..position];
            }
        }
    }
    return path;
};

/// `path` without the separators at its end, the root's own kept.
const trimmed := fn(path: String) -> String {
    let bytes := path.bytes();
    let mut end := bytes.count;
    while end > 1 and is_separator(bytes[end - 1]) limit iterations bytes.count {
        end -= 1;
    }
    return path[..end];
};

/// Where the last part starts.
const name_start := fn(path: String) -> u64 {
    let bytes := path.bytes();
    let mut start := bytes.count;
    while start > 0 and not is_separator(bytes[start - 1]) limit iterations bytes.count {
        start -= 1;
    }
    return start;
};

/// Where the dot of the last part's extension stands, or the end. A dot in front of the name hides the file and starts
/// no extension.
const extension_start := fn(path: String) -> u64 {
    let bytes := path.bytes();
    let first := name_start(path) + 1;
    let mut position := bytes.count;
    while position > first limit iterations bytes.count {
        position -= 1;
        if bytes[position] == DOT {
            return position;
        }
    }
    return bytes.count;
};

/// The last part, a view: `c.txt` of `a/b/c.txt`, and `b` of `a/b/`.
pub const name := fn(path: String) -> String {
    let whole := trimmed(path);
    return whole[name_start(whole)..];
};

/// What the last part stands in, a view: `a/b` of `a/b/c.txt`, `/` of `/a`, and `.` of a name alone.
pub const directory := fn(path: String) -> String {
    let whole := trimmed(path);
    let start := name_start(whole);
    if start == 0 {
        return ".";
    }
    return trimmed(whole[..start]);
};

/// With its dot, a view: `.gz` of `c.tar.gz`, and nothing of `.bashrc`.
pub const extension := fn(path: String) -> String {
    let whole := trimmed(path);
    return whole[extension_start(whole)..];
};

/// The last part without its extension, a view: `c` of `a/b/c.txt`.
pub const stem := fn(path: String) -> String {
    let whole := trimmed(path);
    return whole[name_start(whole) .. extension_start(whole)];
};

/// `path` with `ending` in place of its own, given with or without the dot; an empty one leaves none.
pub const with_extension := fn(
    memory: *mut arena.Arena,
    path: String,
    ending: String,
) -> Result(String, arena.OutOfMemory) {
    let whole := trimmed(path);
    let dot := if ending.count == 0 or text.starts_with(ending, ".") { "" } else { "." };
    return text.join_array(memory, .{ whole[..extension_start(whole)], dot, ending });
};

/// `rest` below `head`, normalized. An absolute `rest` stands for itself.
pub const join := fn(memory: *mut arena.Arena, head: String, rest: String) -> Result(String, arena.OutOfMemory) {
    if head.count == 0 or is_absolute(rest) {
        return normalize(memory, rest);
    }
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    return normalize(memory, text.join_array(scratch, .{ head, SEPARATOR, rest })!);
};

/// One separator between parts, no `.`, and each `..` taken with the part before it; `.` when nothing is left. A `..`
/// above the root is dropped, and one above a relative path's start stays. It reads no links, so `a/../b` is `b` also
/// where `a` is a link to elsewhere.
pub const normalize := fn(memory: *mut arena.Arena, path: String) -> Result(String, arena.OutOfMemory) {
    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);

    let is_rooted := is_absolute(path);
    let mut parts := list.DynamicArray(String).create(scratch);
    // A part holds at least one byte and a separator stands before each but the first.
    _ = parts.reserve((path.count + 1) / 2 + 1)!;
    let bytes := path.bytes();
    let drive_count: u64 = if has_drive(path) { 2 } else { 0 };
    let mut start := drive_count;
    for position in drive_count ..= bytes.count {
        if position < bytes.count and not is_separator(bytes[position]) {
            continue;
        }
        let part := path[start .. position];
        start = position + 1;
        if part.count == 0 or part == "." {
            continue;
        }
        if part == ".." {
            let held := parts.items.count;
            if held > 0 and parts.items[held - 1] != ".." {
                _ = parts.pop();
                continue;
            }
            if is_rooted {
                continue;
            }
        }
        _ = parts.push(part)!;
    }

    let head := if is_share(path) { "//" } else if is_rooted { SEPARATOR } else { "" };
    let mut result := text.Buffer.create(memory);
    // Never longer than the path, but for the `.` that an empty result becomes.
    result.reserve(path.count + 1)!;
    result.write(path[..drive_count])!;
    result.write(head)!;
    for index in 0 .. parts.items.count {
        if index > 0 {
            result.write(SEPARATOR)!;
        }
        result.write(parts.items[index])!;
    }
    if result.view().count == 0 {
        result.write(".")!;
    }
    return result.view();
};

/// Whether `path` is `parent` or lies below it, both normalized and both absolute or both relative to one directory.
pub const contains := fn(parent: String, path: String) -> b8 {
    if not text.starts_with(path, parent) {
        return false;
    }
    // `/ab` starts with `/a` and does not lie in it.
    return path.count == parent.count or text.ends_with(parent, SEPARATOR) or path.bytes()[parent.count] == SLASH;
};
