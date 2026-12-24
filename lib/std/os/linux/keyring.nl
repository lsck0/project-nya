//! The Secret Service through libsecret, which speaks its protocol and encrypts the session, so no secret crosses the
//! bus in the clear. The library is linked as an optional one, `build.link_optional`, R-233, and a machine without it
//! has no keyring. `std/platform/keyring` is the module over it.
scope keyring;

const build := scope "std/build";
const keyring := scope "std/platform/keyring";
const log := scope "std/log";
const secrets := scope "std/crypto/secret";
const platform := scope "std/platform";
const processor := scope "std/os/processor";
const text := scope "std/text";

const LIBRARY := "libsecret-1.so.0\0";

/// The login keyring, which outlives the session.
const COLLECTION := "default\0";

const SERVICE := "service\0";
const ACCOUNT := "account\0";

/// A service no program names, so the search for it matches nothing and unlocks nothing.
const PROBE := "dev.nya.keyring.probe";

const OPEN_LAZY: s32 = 1;

/// A name and its terminator.
const TERMINATED_BYTES: u64 = keyring.NAME_BYTES_MAX + 1;

@c_layout
const SchemaAttribute := struct {
    name: ?*u8 = .none;
    /// 0 for a text.
    kind: s32 = 0;
};

@c_layout
const Schema := struct {
    name: *u8 = "dev.nya.Secret\0".start;
    flags: s32 = 0;
    attributes: SchemaAttribute[32] = .{ .{ name = .some(SERVICE.start) }, .{ name = .some(ACCOUNT.start) } };
    reserved: s32 = 0;
    reserved_pointers: u64[7] = .{};
};

@c_layout
const Refusal := struct {
    domain: u32;
    code: s32;
    message: ?*u8;
};

/// One of GLib's, only ever pointed at.
@c_layout
const Attributes := struct {
    first: u64;
};

@c_import(.{ library = "c" })
const dlopen: fn(path: *u8, flags: s32) -> ?*mut u8;

@c_import(.{ library = "glib-2.0", symbol = "g_hash_table_new" })
const attributes_new: fn(hash: c_fn(fn(key: *u8) -> u32), equal: c_fn(fn(left: *u8, right: *u8) -> s32)) -> *mut
    Attributes;

@c_import(.{ library = "glib-2.0", symbol = "g_hash_table_insert" })
const attributes_insert: fn(attributes: *mut Attributes, key: *u8, value: *u8) -> s32;

@c_import(.{ library = "glib-2.0", symbol = "g_hash_table_unref" })
const attributes_release: fn(attributes: *mut Attributes);

@c_import(.{ library = "glib-2.0", symbol = "g_error_free" })
const refusal_release: fn(refusal: *mut Refusal);

@c_import(.{ library = "secret-1", symbol = "secret_password_storev_sync" })
const password_store: fn(
    schema: *Schema,
    attributes: *mut Attributes,
    collection: *u8,
    label: *u8,
    password: *u8,
    cancellable: ?*mut u8,
    refusal: *mut ?*mut Refusal,
) -> s32;

@c_import(.{ library = "secret-1", symbol = "secret_password_lookupv_nonpageable_sync" })
const password_lookup: fn(
    schema: *Schema,
    attributes: *mut Attributes,
    cancellable: ?*mut u8,
    refusal: *mut ?*mut Refusal,
) -> ?*mut u8;

@c_import(.{ library = "secret-1", symbol = "secret_password_clearv_sync" })
const password_clear: fn(
    schema: *Schema,
    attributes: *mut Attributes,
    cancellable: ?*mut u8,
    refusal: *mut ?*mut Refusal,
) -> s32;

/// Wipes it first.
@c_import(.{ library = "secret-1", symbol = "secret_password_free" })
const password_release: fn(password: *mut u8);

@c_import(.{ library = "c" })
const strlen: fn(bytes: *u8) -> u64;

@c_export("nya_keyring_text_hash")
const text_hash := fn(key: *u8) -> u32 {
    let bytes: Slice(*u8) = .{ start = key, count = strlen(key) };
    let mut hash: u32 = 5381;
    for index in 0 .. bytes.count {
        hash = hash *% 33 +% bytes[index];
    }
    return hash;
};

@c_export("nya_keyring_text_equal")
const text_equal := fn(left: *u8, right: *u8) -> s32 {
    let left_bytes: Slice(*u8) = .{ start = left, count = strlen(left) };
    let right_bytes: Slice(*u8) = .{ start = right, count = strlen(right) };
    let is_same := left_bytes.count == right_bytes.count and text.starts_with(left_bytes, right_bytes);
    return if is_same { 1 } else { 0 };
};

const Name := struct {
    bytes: u8[TERMINATED_BYTES] = .{};
};

const Name.from := fn(value: String) -> Name
requires value.count < TERMINATED_BYTES
{
    let mut name: Name = .{};
    processor.text_write(value.bytes(), name.bytes[..]);
    return name;
};

/// Calls `body` with the two attributes of `key`, whose texts must outlive the table that points at them.
const with_attributes := fn(key: keyring.Key, $body: fn(attributes: *mut Attributes)) {
    let service := Name.from(key.service);
    let account := Name.from(key.account);
    let attributes := attributes_new(text_hash, text_equal);
    defer attributes_release(attributes);
    attributes_insert(attributes, SERVICE.start, &service.bytes[0]);
    attributes_insert(attributes, ACCOUNT.start, &account.bytes[0]);
    body(attributes);
};

/// libsecret gives its reason in words and a number of its own.
const answered := fn(operation: platform.Operation, refusal: ?*mut Refusal) -> Result(void, platform.Failure) {
    if let .some(found) := refusal {
        defer refusal_release(found);
        let code := found.code;
        if let .some(message) := found.message and let .value(reason) := text.from_c(message) {
            log.debug("libsecret refused", .{ operation, code, reason });
        }
        return .error(.{ operation, code });
    }
};

pub const probe := fn(_: *mut platform.Table) -> b8 {
    // Android has no such service. The library stays loaded, as the calls below are bound to it.
    if build.target.os == .android or dlopen(LIBRARY.start, OPEN_LAZY) is .none {
        return false;
    }
    let schema: Schema = .{};
    let mut refusal: ?*mut Refusal = .none;
    let mut found: ?*mut u8 = .none;
    with_attributes(
        .{ service = PROBE, account = PROBE },
        fn[schema, mut refusal, mut found](attributes) {
            found = password_lookup(&schema, attributes, .none, &mut refusal);
        },
    );
    if let .some(password) := found {
        password_release(password);
    }
    return answered(.secret_read, refusal) is .value(_);
};

pub const add := fn(_: *mut platform.Table, key: keyring.Key, secret: String) -> Result(void, platform.Failure) {
    // What a keyring manager lists it under, "service: account".
    let mut label: u8[2 * TERMINATED_BYTES + 2] = .{};
    let mut count := processor.text_write(key.service.bytes(), label[..]);
    count += processor.text_write(": ".bytes(), label[count..]);
    processor.text_write(key.account.bytes(), label[count..]);

    let mut password: u8[keyring.SECRET_BYTES_MAX + 1] = .{};
    defer secrets.wipe(password[..]);
    processor.text_write(secret.bytes(), password[..]);

    let schema: Schema = .{};
    let mut refusal: ?*mut Refusal = .none;
    let mut stored: s32 = 0;
    with_attributes(
        key,
        fn[schema, label, password, mut refusal, mut stored](attributes) {
            stored = password_store(
                &schema,
                attributes,
                COLLECTION.start,
                &label[0],
                &password[0],
                .none,
                &mut refusal,
            );
        },
    );
    answered(.secret_add, refusal)!;
    if stored == 0 {
        return .error(.{ operation = .secret_add, code = 0 });
    }
};

pub const read := fn(_: *mut platform.Table, key: keyring.Key, into: Slice(*mut u8)) -> Result(?u64, platform.Failure) {
    let schema: Schema = .{};
    let mut refusal: ?*mut Refusal = .none;
    let mut found: ?*mut u8 = .none;
    with_attributes(
        key,
        fn[schema, mut refusal, mut found](attributes) {
            found = password_lookup(&schema, attributes, .none, &mut refusal);
        },
    );
    answered(.secret_read, refusal)!;
    let .some(password) := found else {
        return .value(.none);
    };
    defer password_release(password);
    let count := strlen(password);
    if count <= into.count {
        processor.text_write(.{ start = password, count }, into);
    }
    return .value(.some(count));
};

pub const remove := fn(_: *mut platform.Table, key: keyring.Key) -> Result(void, platform.Failure) {
    let schema: Schema = .{};
    let mut refusal: ?*mut Refusal = .none;
    with_attributes(
        key,
        fn[schema, mut refusal](attributes) {
            // It answers false when nothing matched, which is the state asked for.
            password_clear(&schema, attributes, .none, &mut refusal);
        },
    );
    return answered(.secret_remove, refusal);
};
