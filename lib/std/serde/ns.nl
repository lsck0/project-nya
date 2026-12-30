//! `.ns`, nya's own serialization, R-408, R-409: the calls, which take either form, and what stands before the value.
//! `std/serde/ns_text` and `std/serde/ns_binary` are the forms, `std/serde/ns_schema` is what tells old files apart.
scope ns;

const .{ arena, iter, list, meta, slice, text } := scope "std";
const hash := scope "std/hash";

const .{ Error, Input, Stopped, read_finish, write_finish } := scope "std/serde/input";
const .{ BinaryReader, BinaryWriter, binary_read, binary_write } := scope "std/serde/ns_binary";
const .{ NsReader, NsWriter, ns_text_write } := scope "std/serde/ns_text";
const .{ Secrets, Serializable, are_secrets_settled, document_of, secrecy_of, SECRETS_HELP } := scope "std/serde/type";
const .{ document_read } := scope "std/serde/walk";

pub const NS_MAGIC := "ns ";
pub const NS_VERSION: u16 = 1;

/// `\x89nys`.
pub const BINARY_MAGIC: u8[4] = .{ 0x89, 'n', 'y', 's' };

pub const BINARY_HEADER_BYTES: u64 = 24;

/// In the header's flags: a type with a secret, written with `.redact`.
pub const FLAG_REDACTED: u16 = 1;

/// `skipped` and `skipped_more` are for reading, `checksum` for writing.
pub const NsOptions := struct {
    /// Off writes `0`, which no reader checks.
    checksum: b8 = true;
    /// Reads past a name that its enum or union no longer has. The element of a list, a set or a map it stands in is
    /// left out, a field takes its default, and the error it would have been goes in here. Where neither is around it,
    /// it stays an error. A key that the enum of a `Keyed` no longer has goes in here too, once for each type and name.
    /// Past `FINDINGS_MAX` entries the read goes on, and `skipped_more` alone tells of the rest.
    skipped: ?*mut list.DynamicArray(Error) = .none;
    /// Goes up by one for each name that `skipped` had no room for. Without a `skipped`, a read of JSON with
    /// `unknown_fields = .skip` counts every field it steps over here.
    skipped_more: ?*mut u64 = .none;
};

/// Reads either form, told apart by the first bytes, and copies everything into `memory`.
pub const ns_parse := fn(
    T: type,
    bytes: Slice(*u8),
    memory: *mut arena.Arena,
    source: String = "",
    options: NsOptions = .{},
) -> Result(T, Error)
requires T: Serializable
{
    let is_text := not is_binary(bytes);
    let input: Input = .{
        memory,
        bytes,
        source,
        is_text,
        skipped = options.skipped,
        skipped_more = options.skipped_more,
    };
    if is_text {
        let mut reader: NsReader = .{ input };
        return read_finish(T, "ns text", &mut reader.input, document_read(T, &mut reader));
    }
    let mut reader: BinaryReader = .{ input };
    return read_finish(T, "ns binary", &mut reader.input, binary_read(T, &mut reader));
};

/// The text form. Two writes of one value are equal byte for byte. An error leaves `out` as it was, here and in the
/// binary form.
pub const ns_write := fn(
    out: *mut text.Buffer,
    value: $T,
    options: NsOptions = .{},
    $secrets: Secrets = .refused,
) -> Result(void, Error)
requires T: Serializable and meta.require(are_secrets_settled(T, secrets), SECRETS_HELP)
{
    let start := out.count;
    let mut writer := NsWriter.create(context.temporary);
    let written := ns_text_write(out, &mut writer, &value, options, secrets);
    write_finish(T, "ns text", &mut writer.input, out.count - start, written)!;
};

/// The binary form, appended to `out`. The header, the schema and the least the value takes are reserved at once, but
/// what a growing value takes past that grows `out` in its arena, which leaves each old block behind unless `out` is
/// the last thing the arena holds: write into a list of a scratch arena and copy the bytes out once for a large value.
pub const ns_write_binary := fn(
    out: *mut list.DynamicArray(u8),
    value: $T,
    options: NsOptions = .{},
    $secrets: Secrets = .refused,
) -> Result(void, Error)
requires T: Serializable and meta.require(are_secrets_settled(T, secrets), SECRETS_HELP)
{
    let start := out.items.count;
    let mut writer: BinaryWriter = .{
        input = .{ memory = context.temporary },
        out,
        redacts = secrets == .redact and secrecy_of(T) != .open,
    };
    let written := binary_write(&mut writer, &value, options);
    if written is .error(_) {
        out.truncate(start);
    }
    write_finish(T, "ns binary", &mut writer.input, out.items.count - start, written)!;
};

/// The data's version of either form, for a program that reads an old file as the old struct.
pub const ns_version := fn(bytes: Slice(*u8), source: String = "") -> Result(u32, Error) {
    let is_text := not is_binary(bytes);
    let mut input: Input = .{ memory = context.temporary, bytes, source, is_text };
    let header := if is_text { ns_header_read(&mut input) } else { binary_header_read(&mut input) };
    return switch header {
        case .value(found): { .value(found.data_version) };
        case .error(stopped): { .error(input.error(stopped)) };
    };
};

pub const is_binary := fn(bytes: Slice(*u8)) -> b8 {
    return bytes.count > 0 and bytes[0] == BINARY_MAGIC[0];
};

const Header := struct {
    data_version: u32;
    /// Where what the checksum covers starts.
    start: u64;
    /// The binary form's.
    schema_bytes: u32 = 0;
};

/// Reads the first line and holds what follows it to the checksum. `mend` goes on past one that does not fit.
pub const ns_header_read := fn(input: *mut Input) -> Result(Header, Stopped) {
    if not text.starts_with(input.bytes, NS_MAGIC.bytes()) {
        return .error(input.stop_syntax("`ns ` or the binary form's `\\x89nys`", input.front_words()));
    }
    input.position = NS_MAGIC.count;
    let format_at := input.position;
    let .value(format) := u32.parse(input.number_read()!) else {
        input.position = format_at;
        return .error(input.stop_syntax("the format's version", input.front_words()));
    };
    if format != NS_VERSION {
        let failure := input.failure_at(format_at, f"format {NS_VERSION}", f"{format}");
        return .error(input.stop(.version_differs(failure)));
    }
    input.byte_expect(' ')!;
    let version_at := input.position;
    let .value(data_version) := u32.parse(input.number_read()!) else {
        input.position = version_at;
        return .error(input.stop_syntax("the data's version, a u32", input.front_words()));
    };
    // Known from here on, also where the rest of the line is damaged.
    input.data_version = .some(data_version);
    input.byte_expect(' ')!;
    let checksum_at := input.position;
    let stated := input.word_read();
    let is_hexadecimal := stated.bytes() |> iter.all(fn(byte) text.is_digit(*byte) or ('a' <= *byte and *byte <= 'f'));
    if stated != "0" and not (stated.count == 16 and is_hexadecimal) {
        input.position = checksum_at;
        return .error(input.stop_syntax("a checksum of 16 lowercase hexadecimal digits, or 0", stated));
    }
    // Git may have turned the line ends of a text file into CRLF.
    let has_returns := input.front() == 0x0D;
    if has_returns {
        input.position += 1;
    }
    input.byte_expect('\n')!;
    let content := input.bytes[input.position..];
    if stated != "0" {
        let actual := hash.xxh3(if has_returns { returns_drop(content, input.scratch())! } else { content });
        if f"{actual:0>16x}" != stated {
            input.overlook(checksum_stop(input, checksum_at))!;
        }
    }
    return .value(.{ data_version, start = input.position });
};

/// Shows neither checksum: that of a short file whose one unknown is a secret tells the secret.
const checksum_stop := fn(input: *mut Input, offset: u64) -> Stopped {
    return input.stop(.corrupt(input.failure_at(offset, "the content its checksum was made of", "other content")));
};

/// A copy in which every CRLF is an LF.
const returns_drop := fn(bytes: Slice(*u8), scratch: *mut arena.Arena) -> Result(Slice(*u8), arena.OutOfMemory) {
    let kept_bytes := scratch.push_uninitialized(u8, bytes.count)!;
    let mut count: u64 = 0;
    for index in 0 .. bytes.count {
        if bytes[index] == 0x0D and index + 1 < bytes.count and bytes[index + 1] == '\n' {
            continue;
        }
        kept_bytes[count] = bytes[index];
        count += 1;
    }
    return .value(kept_bytes[..count]);
};

/// A file may be older than its reader, never newer. Only `mend` goes on past the error.
pub const version_check := fn(input: *mut Input, header: Header, T: type, offset: u64) -> Result(void, Stopped) {
    const VERSION := document_of(T).version;
    if header.data_version > VERSION {
        let failure := input.failure_at(offset, f"at most version {VERSION}", f"{header.data_version}");
        input.overlook(input.stop(.version_differs(failure)))!;
        input.is_from_newer = true;
    }
    input.data_version = .some(header.data_version);
};

/// Holds the content to the checksum and leaves the reader at the schema.
pub const binary_header_read := fn(input: *mut Input) -> Result(Header, Stopped) {
    let magic := input.take(BINARY_MAGIC.count, "the binary form's first bytes, `\\x89nys`")!;
    if not slice.equal(magic, BINARY_MAGIC[..]) {
        input.position = 0;
        return .error(input.stop_syntax("the binary form's first bytes, `\\x89nys`", "other bytes"));
    }
    let format := input.number_take(u16)!;
    if format != NS_VERSION {
        return .error(input.stop(.version_differs(input.failure_at(4, f"format {NS_VERSION}", f"{format}"))));
    }
    let flags := input.number_take(u16)!;
    if (flags & ~FLAG_REDACTED) != 0 {
        let failure := input.failure_at(6, "flags this reader knows", "a flag of a later format");
        return .error(input.stop(.version_differs(failure)));
    }
    input.is_redacted = flags == FLAG_REDACTED;
    let data_version := input.number_take(u32)!;
    let schema_bytes := input.number_take(u32)!;
    let checksum := input.number_take(u64)!;
    if schema_bytes > input.bytes.count - input.position {
        input.position = 12;
        return .error(input.stop_syntax("a schema inside the file", f"{schema_bytes} bytes of one"));
    }
    if checksum != 0 {
        let actual := hash.xxh3(input.bytes[input.position..]);
        if actual != checksum {
            return .error(checksum_stop(input, 16));
        }
    }
    return .value(.{ data_version, start = input.position, schema_bytes });
};
