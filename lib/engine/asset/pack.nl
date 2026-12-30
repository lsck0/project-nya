//! Many files in one, for a program that ships its assets beside itself. A build step writes the pack, and
//! `#asset.Settings.{ from = .pack }` reads it:
//!
//! ```nya
//! let written := pack.write("out/assets.pack", .{ "assets", "engine/art" }, .{ root = "." })!;
//! ```
//!
//! Each file is stored on its own, so one is read without the others, and is checked against its hash when it is.
//!
//! The numbers of the format are little endian. 48 bytes stand in front: `nyapack` and a 1, then as `u64` the number of
//! files, where the index starts, its bytes, and its wyhash, and 8 bytes of zero. The files follow, and then the index: an
//! entry of 40 bytes for each file in the order of their paths, `u32` start and `u32` bytes of its path among the paths
//! behind the entries, then as `u64` where it lies, its stored bytes, its own bytes and the wyhash of what is stored.
scope pack;

const arena := scope "std/arena";
const asset := scope "engine/asset";
const convert := scope "std/convert";
const file := scope "std/file";
const hash := scope "std/hash";
const iter := scope "std/iter";
const list := scope "std/list";
const log := scope "std/log";
const lz4 := scope "lz4";
const math := scope "std/math";
const meta := scope "std/meta";
const paths := scope "std/path";
const sha := scope "std/crypto/hash";
const slice := scope "std/slice";
const storage := scope "std/memory";
const text := scope "std/text";

const MAGIC: u8[8] = .{ 'n', 'y', 'a', 'p', 'a', 'c', 'k', 1 };
const HEADER_BYTES: u64 = 48;
const ENTRY_BYTES: u64 = 40;

/// Files larger than this are stored as they are: LZ4 counts in `int`.
const COMPRESSED_BYTES_MAX: u64 = 0x7E000000;

pub const Entry := struct {
    /// From the project's root, as `asset.Source.path`.
    path: String;
    offset: u64;
    stored_bytes: u64;
    /// More than `stored_bytes` where the file is compressed.
    size_bytes: u64;
    hash: u64;
} requires stored_bytes <= size_bytes;

pub const Pack := struct {
    file: file.File;
    /// Sorted by path.
    entries: Slice(*Entry);
};

pub const OpenError := union {
    not_found: file.NotFound;
    failed: file.Failure;
    out_of_memory;
    /// No pack, cut short, or changed since it was written.
    damaged: String;
};

const number := fn(T: type, bytes: Slice(*u8), at: u64) -> T
requires at + meta.size_of(T) <= bytes.count
{
    let mut value: T = 0;
    for index in 0 .. meta.size_of(T) {
        value |= T.(bytes[at + index]) << convert.exact(u32, index * 8);
    }
    return value;
};

const number_put := fn(bytes: Slice(*mut u8), at: u64, value: $T) {
    for index in 0 .. meta.size_of(T) {
        bytes[at + index] = convert.truncate(u8, value >> convert.exact(u32, index * 8));
    }
};

/// The whole of `into`, or false where the file ends before.
const read_whole := fn(opened: *mut file.File, into: Slice(*mut u8), offset: u64) -> Result(b8, file.Error) {
    let mut taken: u64 = 0;
    while taken < into.count limit none {
        let count := opened.read_at(into[taken..], offset + taken)!;
        if count == 0 {
            return false;
        }
        taken += count;
    }
    return true;
};

/// Reads the index into `memory` and keeps the file open, so it may be replaced on the disk meanwhile.
pub const Pack.open := fn(
    path: String,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Pack, OpenError) {
    let mut opened := file.File.open(path, .{}, site)!;
    defer(.error) opened.close();
    let size := opened.information()!.size_bytes;
    let mut head: u8[HEADER_BYTES] = .{};
    if not read_whole(&mut opened, head[..], 0)! or head[0 .. MAGIC.count] != MAGIC[..] {
        return .error(.damaged("the file is no pack of assets"));
    }
    let count := number(u64, head[..], 8);
    let start := number(u64, head[..], 16);
    let index_bytes := number(u64, head[..], 24);
    if start > size or index_bytes > size - start or count > index_bytes / ENTRY_BYTES {
        return .error(.damaged("the pack is cut short"));
    }
    let index := memory.push_uninitialized(u8, index_bytes)!;
    if not read_whole(&mut opened, index, start)! or hash.wyhash(index) != number(u64, head[..], 32) {
        return .error(.damaged("the pack's index was changed or is cut short"));
    }
    let entries := memory.push_uninitialized(Entry, count)!;
    let names := index[(count * ENTRY_BYTES)..];
    for position in 0 .. count {
        let at := position * ENTRY_BYTES;
        let name_start := u64.(number(u32, index, at));
        let name_bytes := u64.(number(u32, index, at + 4));
        let offset := number(u64, index, at + 8);
        let stored_bytes := number(u64, index, at + 16);
        let size_bytes := number(u64, index, at + 24);
        // The hash holds for a pack somebody wrote wrong too, so nothing in it is believed.
        if name_start > names.count or name_bytes > names.count - name_start or offset > size
            or stored_bytes > size - offset or stored_bytes > size_bytes
            {
                return .error(.damaged("an entry of the pack lies outside of it"));
            }
        let .value(name) := text.from_utf8(names[name_start .. name_start + name_bytes]) else {
            return .error(.damaged("a path in the pack is no UTF-8"));
        };
        entries[position] = .{ path = name, offset, stored_bytes, size_bytes, hash = number(u64, index, at + 32) };
        if position > 0 and entries[position - 1].path >= name {
            return .error(.damaged("the paths of the pack are out of order"));
        }
    }
    log.info("a pack of assets is open", .{ path, files = count, bytes = size });
    return .value(.{ file = opened, entries });
};

#resource.Release
pub const Pack.close := fn(pack: *mut Pack) {
    pack.file.close();
};

pub const Pack.find := fn(pack: *Pack, path: String) -> ?*Entry {
    let mut low: u64 = 0;
    let mut high := pack.entries.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        let entry := &pack.entries[middle];
        if entry.path == path {
            return .some(entry);
        }
        if entry.path < path {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return .none;
};

/// The file's bytes as they were packed. Any number of threads may read at once.
pub const Pack.read := fn(
    pack: *mut Pack,
    path: String,
    memory: *mut arena.Arena,
) -> Result(Slice(*u8), asset.Failure) {
    let .some(entry) := pack.find(path) else {
        // The system's number for a missing file, as a directory would give it.
        return .error(.not_found(.{ path, operation = .open, code = 2 }));
    };
    let stored := memory.push_uninitialized(u8, entry.stored_bytes)!;
    if not read_whole(&mut pack.file, stored, entry.offset)! or hash.wyhash(stored) != entry.hash {
        return .error(.malformed("the pack was changed since it was written"));
    }
    if entry.stored_bytes == entry.size_bytes {
        return .value(stored);
    }
    let is_countable := entry.size_bytes <= COMPRESSED_BYTES_MAX and entry.stored_bytes <= COMPRESSED_BYTES_MAX;
    if not is_countable {
        return .error(.malformed("the pack names a compressed file larger than it may be"));
    }
    let whole := memory.push_uninitialized(u8, entry.size_bytes)!;
    let written := @trace("asset.expand") {
        lz4.LZ4_decompress_safe(
            meta.cast(*c_char, stored.start),
            meta.cast(*mut c_char, whole.start),
            convert.exact(c_int, stored.count),
            convert.exact(c_int, whole.count),
        )
    };
    if written < 0 or convert.exact(u64, written) != whole.count {
        return .error(.malformed("a compressed file of the pack does not expand"));
    }
    return .value(whole);
};

/// One number for all paths and contents: a server takes a client only with the same one.
pub const Pack.digest := fn(pack: *Pack) -> sha.Digest(sha.SHA256_BYTES) {
    let mut running := sha.Sha256.create();
    for entry in pack.entries {
        running.write(entry.path.bytes());
        // The zero behind the path keeps "a" and "bc" apart from "ab" and "c".
        let mut numbers: u8[17] = .{};
        number_put(numbers[..], 1, entry.size_bytes);
        number_put(numbers[..], 9, entry.hash);
        running.write(numbers[..]);
    }
    return running.finish();
};

/// Where an artist's machine shows in an exported file, which then would be shipped.
const PRIVATE_PATHS: String[_] = .{ "/home/", "/Users/", "/tmp/", "C:\\Users\\", "C:/Users/" };

pub const WriteOptions := struct {
    /// Paths in the pack are seen from here, as those of the constants are from the project's root.
    root: String = ".";
    /// What an editor keeps beside its export, and the program's own source.
    skipped: Slice(*String) = .{
        ".blend",
        ".blend1",
        ".aseprite",
        ".ase",
        ".psd",
        ".kra",
        ".xcf",
        ".nl",
        ".ni",
        ".c",
        ".h",
        ".keep",
    };
    /// What compression has to save to be worth expanding the file at each load.
    saved_bytes_min: u64 = 128;
    /// Packs also a file that names a directory of the machine it was made on.
    allows_private_paths: b8 = false;
};

pub const Written := struct {
    files: u64 = 0;
    compressed: u64 = 0;
    size_bytes: u64 = 0;
    stored_bytes: u64 = 0;
};

pub const WriteError := union {
    not_found: file.NotFound;
    failed: file.Failure;
    not_utf8: file.NotUtf8;
    out_of_memory;
    /// Each was logged with its reason.
    refused: u64;
};

/// Writes all files below `directories`, each seen from `options.root`, to `path`, which is replaced once the new pack is
/// whole. The same files make the same bytes: a pack that lies below one of the directories is not packed itself.
pub const write := fn(
    path: String,
    directories: Slice(*String),
    options: WriteOptions = .{},
) -> Result(Written, WriteError) {
    let mut memory := arena.Arena.create(.{ name = "pack paths", capacity_bytes = 1 << 32 })!;
    defer memory.destroy();
    let partial := f"{path}.part";
    let found := files_find(directories, &options, .{ path, partial }, &mut memory)!;
    let mut out := file.File.create(partial)!;
    defer(.error) _ = file.remove(partial);
    let written := @trace("asset.pack") {
        defer out.close();
        let done := files_write(&mut out, found, &options, &mut memory)!;
        out.flush()!;
        done
    };
    file.rename(partial, path)!;
    log.info(
        "assets packed",
        .{ path, files = written.files, compressed = written.compressed, written.size_bytes, written.stored_bytes },
    );
    return .value(written);
};

/// Their paths from the root, sorted, and each once, without those the pack itself is written to.
const files_find := fn(
    directories: Slice(*String),
    options: *WriteOptions,
    own: String[2],
    memory: *mut arena.Arena,
) -> Result(Slice(*String), WriteError) {
    let mut written: (?file.Identity)[2] = .{};
    for index in 0 .. own.count {
        written[index] = switch file.information(own[index]) {
            case .value(found): { .some(found.identity) };
            case .error(.not_found(_)): { .none };
            case .error(.failed(refusal)): { return .error(.failed(refusal)); };
        };
    }
    let mut found := list.DynamicArray(String).create(memory);
    let mut refused: u64 = 0;
    for directory in directories {
        let mut entries := file.walk(paths.join(memory, options.root, *directory)!, memory)!;
        defer entries.close();
        for item in &mut entries {
            let entry := item!;
            let identity: ?file.Identity = .some(entry.information.identity);
            let is_own := identity == written[0] or identity == written[1];
            if entry.information.kind != .file or is_own or is_skipped(entry.path, options) {
                continue;
            }
            let whole := paths.join(memory, *directory, entry.path)!;
            if not is_plain(whole) {
                log.error("a file to pack has a name other systems may not take", .{ path = whole });
                refused += 1;
            }
            found.push(whole)!;
        }
    }
    if refused > 0 {
        return .error(.refused(refused));
    }
    slice.sort(found.items, .some(arena.scratch(memory)));
    // Two directories of which one lies in the other list a file twice.
    let mut kept: u64 = 0;
    for index in 0 .. found.items.count {
        if kept == 0 or found.items[kept - 1] != found.items[index] {
            found.items[kept] = found.items[index];
            kept += 1;
        }
    }
    return .value(found.items[..kept]);
};

const is_skipped := fn(path: String, options: *WriteOptions) -> b8 {
    for ending in options.skipped {
        if text.ends_with(path, *ending) {
            return true;
        }
    }
    return false;
};

/// Letters and digits of ASCII, `_`, `.`, `-` and `/`, which every system and archive spells alike.
const is_plain := fn(path: String) -> b8 {
    for byte in path.bytes() {
        let is_letter := (*byte | 0x20) >= 'a' and (*byte | 0x20) <= 'z';
        let is_digit := *byte >= '0' and *byte <= '9';
        if not is_letter and not is_digit and *byte != '_' and *byte != '.' and *byte != '-' and *byte != '/' {
            return false;
        }
    }
    return true;
};

const private_path := fn(content: Slice(*u8)) -> ?String {
    for marker in PRIVATE_PATHS {
        if text.contains(content, marker.bytes()) {
            return .some(*marker);
        }
    }
    return .none;
};

const files_write := fn(
    out: *mut file.File,
    found: Slice(*String),
    options: *WriteOptions,
    memory: *mut arena.Arena,
) -> Result(Written, WriteError) {
    let mut written: Written = .{ files = found.count };
    let mut names_bytes: u64 = 0;
    for path in found {
        names_bytes += path.count;
    }
    let entries_bytes := found.count * ENTRY_BYTES;
    let index := memory.push_slice(u8, entries_bytes + names_bytes)!;
    let mut content_memory := arena.Arena.create(.{ name = "pack file", capacity_bytes = 1 << 34 })!;
    defer content_memory.destroy();
    let mut offset := HEADER_BYTES;
    let mut name_start: u64 = 0;
    let mut refused: u64 = 0;
    for (position, path) in found |> iter.enumerate() {
        content_memory.reset();
        let content := file.read_all(paths.join(&mut content_memory, options.root, *path)!, &mut content_memory)!;
        if not options.allows_private_paths and let .some(marker) := private_path(content) {
            log.error(
                "a file to pack names a directory of the machine it was made on; export it with relative paths",
                .{ path = *path, marker },
            );
            refused += 1;
            continue;
        }
        let stored := compress(content, options.saved_bytes_min, &mut content_memory)!;
        out.write_at(stored, offset)!;
        let at := position * ENTRY_BYTES;
        number_put(index, at, convert.exact(u32, name_start));
        number_put(index, at + 4, convert.exact(u32, path.count));
        number_put(index, at + 8, offset);
        number_put(index, at + 16, stored.count);
        number_put(index, at + 24, content.count);
        number_put(index, at + 32, hash.wyhash(stored));
        let name_at := entries_bytes + name_start;
        storage.copy(index[name_at .. name_at + path.count], path.bytes());
        name_start += path.count;
        offset += stored.count;
        written.size_bytes += content.count;
        written.stored_bytes += stored.count;
        written.compressed += if stored.count < content.count { 1 } else { 0 };
    }
    if refused > 0 {
        return .error(.refused(refused));
    }
    out.write_at(index, offset)!;
    let mut head: u8[HEADER_BYTES] = .{};
    storage.copy(head[0 .. MAGIC.count], MAGIC[..]);
    number_put(head[..], 8, found.count);
    number_put(head[..], 16, offset);
    number_put(head[..], 24, index.count);
    number_put(head[..], 32, hash.wyhash(index));
    out.write_at(head[..], 0)!;
    return .value(written);
};

/// `content` itself where compressing it saves too little, as with a PNG.
const compress := fn(
    content: Slice(*u8),
    saved_bytes_min: u64,
    memory: *mut arena.Arena,
) -> Result(Slice(*u8), arena.OutOfMemory) {
    if content.count == 0 or content.count > COMPRESSED_BYTES_MAX {
        return .value(content);
    }
    let count := convert.exact(c_int, content.count);
    let bound := lz4.LZ4_compressBound(count);
    let packed := memory.push_uninitialized(u8, convert.exact(u64, bound))!;
    let taken := lz4.LZ4_compress_default(
        meta.cast(*c_char, content.start),
        meta.cast(*mut c_char, packed.start),
        count,
        bound,
    );
    let packed_bytes := convert.exact(u64, taken);
    // Never of the same size, by which `Pack.read` tells a file stored as it is.
    if packed_bytes == 0 or packed_bytes + math.max(saved_bytes_min, 1) > content.count {
        return .value(content);
    }
    return .value(packed[..packed_bytes]);
};
