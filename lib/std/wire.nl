//! The bytes of a message: integers in one to ten bytes, short ones first, and fixed ones lowest byte first. A message
//! comes from a stranger, so a reader never traps on it. It stops at the first thing that is wrong, gives zeroes from
//! there on, and `finish` says whether the whole was sound; nothing read before that may be acted on.
//!
//! ```nya
//! let mut writer: wire.Writer = .{ bytes = storage[..] };
//! writer.unsigned(tick);
//! let .some(message) := writer.written() else { return .error(.too_large); };
//!
//! let mut reader: wire.Reader = .{ bytes = message };
//! let tick := reader.unsigned();
//! if not reader.finish() { return .error(.malformed); }
//! ```
scope wire;

const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";

/// The bytes of the word that `fixed` widens a value to.
const WORD_BYTES: u64 = 8;

/// The most bytes `unsigned` and `signed` write.
pub const VARINT_BYTES_MAX: u64 = 10;

const MORE: u8 = 0x80;

/// Fills bytes the caller owns. One value that does not fit spoils the whole, so `written` is the one place to check.
pub const Writer := struct {
    bytes: Slice(*mut u8);
    count: u64 = 0;
    is_full: b8 = false;
};

/// What was written, or `.none` when something did not fit.
pub const Writer.written := fn(writer: *Writer) -> ?Slice(*u8) {
    if writer.is_full {
        return .none;
    }
    return .some(writer.bytes[0 .. writer.count]);
};

pub const Writer.room := fn(writer: *Writer) -> u64 {
    return if writer.is_full { 0 } else { writer.bytes.count - writer.count };
};

pub const Writer.byte := fn(writer: *mut Writer, value: u8) {
    if writer.room() == 0 {
        writer.is_full = true;
        return;
    }
    writer.bytes[writer.count] = value;
    writer.count += 1;
};

/// The bytes alone, without their count.
pub const Writer.append := fn(writer: *mut Writer, values: Slice(*u8)) {
    if writer.room() < values.count {
        writer.is_full = true;
        return;
    }
    storage.copy(writer.bytes[writer.count .. writer.count + values.count], values);
    writer.count += values.count;
};

/// The count of the bytes, then the bytes.
pub const Writer.block := fn(writer: *mut Writer, values: Slice(*u8)) {
    writer.unsigned(values.count);
    writer.append(values);
};

pub const Writer.text := fn(writer: *mut Writer, value: String) {
    writer.block(value.bytes());
};

/// All bytes of `value`, lowest first: every target is little-endian, so they are the first bytes of the widened value.
pub const Writer.fixed := fn(writer: *mut Writer, value: $T)
requires T: Unsigned
{
    let size := meta.size_of(T);
    if writer.room() < size {
        writer.is_full = true;
        return;
    }
    let wide := convert.truncate(u64, value);
    let copied := math.min(size, WORD_BYTES);
    storage.copy(writer.bytes[writer.count .. writer.count + copied], meta.bytes(&wide)[0 .. copied]);
    writer.count += copied;
    // A value wider than a word has nothing above its word, as it is widened to one.
    storage.fill(writer.bytes[writer.count .. writer.count + (size - copied)], 0);
    writer.count += size - copied;
};

/// Seven bits a byte, so a value below 128 takes one.
pub const Writer.unsigned := fn(writer: *mut Writer, value: u64) {
    let mut rest := value;
    while rest >= MORE limit iterations VARINT_BYTES_MAX {
        writer.byte(convert.truncate(u8, rest) | MORE);
        rest = rest >> 7;
    }
    writer.byte(convert.truncate(u8, rest));
};

/// As `unsigned`, with 0, -1, 1, -2 as 0, 1, 2, 3, so a small number stays short on either side of zero.
pub const Writer.signed := fn(writer: *mut Writer, value: s64) {
    writer.unsigned(signed_fold(value));
};

/// Takes back everything from `count` on, a mark read from `writer.count` before.
pub const Writer.rewind := fn(writer: *mut Writer, count: u64)
requires count <= writer.count
{
    writer.count = count;
    writer.is_full = false;
};

pub const signed_fold := fn(value: s64) -> u64 {
    let doubled := math.bits(value) << 1;
    return if value < 0 { ~doubled } else { doubled };
};

pub const signed_unfold := fn(folded: u64) -> s64 {
    let half := folded >> 1;
    return convert.truncate(s64, if (folded & 1) == 1 { ~half } else { half });
};

/// How many bytes `Writer.unsigned` takes for `value`.
pub const unsigned_bytes := fn(value: u64) -> u64 {
    let mut rest := value;
    let mut count: u64 = 1;
    while rest >= MORE limit iterations VARINT_BYTES_MAX {
        rest = rest >> 7;
        count += 1;
    }
    return count;
};

pub const Reader := struct {
    bytes: Slice(*u8);
    position: u64 = 0;
    /// Something read did not make sense. Everything read since is zero.
    is_broken: b8 = false;
};

/// Whether everything read was sound and nothing is left over.
pub const Reader.finish := fn(reader: *Reader) -> b8 {
    return not reader.is_broken and reader.position == reader.bytes.count;
};

pub const Reader.rest_count := fn(reader: *Reader) -> u64 {
    return if reader.is_broken { 0 } else { reader.bytes.count - reader.position };
};

/// Says that what was read makes no sense to the caller, which spoils the message as a short one does.
pub const Reader.refuse := fn(reader: *mut Reader) {
    reader.is_broken = true;
};

pub const Reader.byte := fn(reader: *mut Reader) -> u8 {
    if reader.rest_count() == 0 {
        reader.is_broken = true;
        return 0;
    }
    let value := reader.bytes[reader.position];
    reader.position += 1;
    return value;
};

/// The next `count` bytes where they stand, none of them when fewer are left.
pub const Reader.take := fn(reader: *mut Reader, count: u64) -> Slice(*u8) {
    if reader.rest_count() < count {
        reader.is_broken = true;
        return .{};
    }
    let taken := reader.bytes[reader.position .. reader.position + count];
    reader.position += count;
    return taken;
};

/// What `Writer.block` wrote, of at most `count_max` bytes.
pub const Reader.block := fn(reader: *mut Reader, count_max: u64) -> Slice(*u8) {
    let count := reader.unsigned();
    if count > count_max {
        reader.is_broken = true;
        return .{};
    }
    return reader.take(count);
};

pub const Reader.fixed := fn(reader: *mut Reader, T: type) -> T
requires T: Unsigned
{
    let size := meta.size_of(T);
    let taken := reader.take(size);
    let mut wide: u64 = 0;
    if not reader.is_broken {
        let copied := math.min(size, WORD_BYTES);
        storage.copy(meta.bytes_mut(&mut wide)[0 .. copied], taken[0 .. copied]);
    }
    return convert.truncate(T, wide);
};

/// Refuses what `Writer.unsigned` never writes: more than 64 bits, and zeroes that make a value longer than it is.
pub const Reader.unsigned := fn(reader: *mut Reader) -> u64 {
    let mut value: u64 = 0;
    for index in 0 .. VARINT_BYTES_MAX {
        let byte := reader.byte();
        if reader.is_broken {
            return 0;
        }
        let is_last := index == VARINT_BYTES_MAX - 1;
        if (is_last and byte > 1) or (index > 0 and byte == 0) {
            break;
        }
        value = value | (u64.(byte & ~MORE) << (index * 7));
        if byte < MORE {
            return value;
        }
    }
    reader.is_broken = true;
    return 0;
};

pub const Reader.signed := fn(reader: *mut Reader) -> s64 {
    return signed_unfold(reader.unsigned());
};

/// `unsigned`, of at most `value_max`.
pub const Reader.bounded := fn(reader: *mut Reader, value_max: u64) -> u64 {
    let value := reader.unsigned();
    if value > value_max {
        reader.is_broken = true;
        return 0;
    }
    return value;
};
