//! The hash of what the renderers were asked to draw. It is taken over the calls and their arguments, before a window,
//! a device or a batch has any say, so a headless run of a seed gives the number a run with a GPU gives, and the C
//! engine's for the same calls.
scope record;

const hash := scope "std/hash";
const math := scope "std/math";
const meta := scope "std/meta";

/// The names kept of the calls, a debug window's list.
const CALLS_KEPT: u64 = 32;

pub const Record := struct {
    digest: u64 = hash.fnv1a(.{});
    call_count: u64 = 0;
    is_running: b8 = false;
    /// The last calls' names and the digest after each, in a ring, so two runs that part show where.
    calls: Call[CALLS_KEPT] = .{};
};

pub const Call := struct {
    name: String = "";
    /// The digest before the call's own arguments.
    digest: u64 = 0;
};

/// Opens a call. Its arguments follow in the C engine's order.
pub const Record.call := fn(record: *mut Record, name: String) {
    if not record.is_running {
        return;
    }
    record.calls[record.call_count % CALLS_KEPT] = .{ name, digest = record.digest };
    record.call_count += 1;
    record.write(name);
};

const Record.bytes := fn(record: *mut Record, bytes: Slice(*u8)) {
    record.digest = hash.fnv1a(bytes, record.digest);
};

/// As C hashes a text: a byte that says whether it is null, the text and its end.
pub const Record.write := fn(record: *mut Record, value: String) {
    if record.is_running {
        record.bytes(.{ 0 });
        record.bytes(value.bytes());
        record.bytes(.{ 0 });
    }
};

/// A scalar by its bytes, a vector lane by lane and a struct field by field in the order it declares them.
pub const Record.write := fn(record: *mut Record, value: $T)
requires T != String
{
    if not record.is_running {
        return;
    }
    switch meta.kind(T) {
        case .struct: {
            unroll for field in meta.fields(T) {
                record.write(meta.field_get(value, field));
            }
        };
        case .vector: {
            for lane in 0 .. T.count {
                let part := value[lane];
                record.bytes(meta.bytes(&part));
            }
        };
        case .bool: {
            let byte: u8 = if value { 1 } else { 0 };
            record.bytes(meta.bytes(&byte));
        };
        case _: { record.bytes(meta.bytes(&value)); };
    }
};

/// The last calls, oldest first.
pub const Record.recent := fn(record: *Record, position: u64) -> ?Call {
    let kept := math.min(record.call_count, CALLS_KEPT);
    if position >= kept {
        return .none;
    }
    return .some(record.calls[(record.call_count - kept + position) % CALLS_KEPT]);
};
