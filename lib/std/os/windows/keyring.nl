//! The Credential Manager: one generic credential for each key, kept for this user on this machine and encrypted under
//! the login. `std/platform/keyring` is the module over it.
scope keyring;

const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const keyring := scope "std/platform/keyring";
const platform := scope "std/platform";
const processor := scope "std/os/processor";
const secrets := scope "std/crypto/secret";

const GENERIC: u32 = 1;
/// Kept on this machine after the user logs off, and not carried to others.
const PERSIST_LOCAL_MACHINE: u32 = 2;

const NAME_BYTES: u64 = keyring.NAME_BYTES_MAX + 1;

/// Each byte of the two names as at most three, the prefix, a length of three digits, two colons and the terminator.
const TARGET_BYTES: u64 = 2 * 3 * NAME_BYTES + 10;

@c_layout
const Credential := struct {
    flags: u32 = 0;
    kind: u32 = GENERIC;
    target: *u8;
    comment: ?*u8 = .none;
    written: u64 = 0;
    secret_bytes: u32 = 0;
    secret: ?*mut u8 = .none;
    persistence: u32 = PERSIST_LOCAL_MACHINE;
    attribute_count: u32 = 0;
    attributes: ?*u8 = .none;
    target_alias: ?*u8 = .none;
    user: ?*u8 = .none;
};

// The calls that end in A take UTF-8, by the code page every nya executable declares, R-301.
@c_import(.{ library = "advapi32", symbol = "CredWriteA" })
const credential_write: fn(credential: *Credential, flags: u32) -> s32;

@c_import(.{ library = "advapi32", symbol = "CredReadA" })
const credential_read: fn(target: *u8, kind: u32, flags: u32, out: *mut ?*mut Credential) -> s32;

@c_import(.{ library = "advapi32", symbol = "CredDeleteA" })
const credential_delete: fn(target: *u8, kind: u32, flags: u32) -> s32;

@c_import(.{ library = "advapi32", symbol = "CredFree" })
const credential_release: fn(credential: *mut Credential);

/// `nya:<length of service>:<service>:<account>`, terminated. The length keeps two keys apart whose names hold a colon.
/// Windows looks a target up without regard to case, so every byte but a small letter, a digit and `-._` is written as
/// `%` and two digits, and two names that differ in case stay two.
const target_of := fn(key: keyring.Key) -> u8[TARGET_BYTES] {
    let mut target: u8[TARGET_BYTES] = .{};
    let mut count := processor.text_write(f"nya:{key.service.count}:".bytes(), target[..]);
    count += name_write(key.service, target[count..]);
    target[count] = ':';
    count += 1;
    name_write(key.account, target[count..]);
    return target;
};

const DIGITS := "0123456789abcdef";

const name_write := fn(name: String, into: Slice(*mut u8)) -> u64 {
    let mut count: u64 = 0;
    for byte in name.bytes() {
        let is_small := *byte >= 'a' and *byte <= 'z';
        let is_plain := is_small or (*byte >= '0' and *byte <= '9') or *byte == '-' or *byte == '.' or *byte == '_';
        if is_plain {
            into[count] = *byte;
            count += 1;
        } else {
            into[count] = '%';
            into[count + 1] = DIGITS.bytes()[*byte >> 4];
            into[count + 2] = DIGITS.bytes()[*byte & 15];
            count += 3;
        }
    }
    return count;
};

/// It is part of the system.
pub const probe := fn(_: *mut platform.Table) -> b8 {
    return true;
};

pub const add := fn(_: *mut platform.Table, key: keyring.Key, secret: String) -> Result(void, platform.Failure) {
    let target := target_of(key);
    let mut user: u8[NAME_BYTES] = .{};
    processor.text_write(key.account.bytes(), user[..]);
    let mut bytes: u8[keyring.SECRET_BYTES_MAX] = .{};
    defer secrets.wipe(bytes[..]);
    let count := processor.text_write(secret.bytes(), bytes[..]);
    let credential: Credential = .{
        target = &target[0],
        secret_bytes = convert.exact(u32, count),
        secret = .some(&mut bytes[0]),
        user = .some(&user[0]),
    };
    if credential_write(&credential, 0) == 0 {
        return .error(.{ operation = .secret_add, code = code.last() });
    }
};

pub const read := fn(_: *mut platform.Table, key: keyring.Key, into: Slice(*mut u8)) -> Result(?u64, platform.Failure) {
    let target := target_of(key);
    let mut found: ?*mut Credential = .none;
    if credential_read(&target[0], GENERIC, 0, &mut found) == 0 {
        let number := code.last();
        if number == code.NOT_FOUND {
            return .value(.none);
        }
        return .error(.{ operation = .secret_read, code = number });
    }
    let .some(credential) := found else {
        return .error(.{ operation = .secret_read, code = 0 });
    };
    defer credential_release(credential);
    let .some(secret) := credential.secret else {
        return .value(.some(0));
    };
    let bytes: Slice(*mut u8) = .{ start = secret, count = credential.secret_bytes };
    defer secrets.wipe(bytes);
    if bytes.count <= into.count {
        processor.text_write(bytes, into);
    }
    return .value(.some(bytes.count));
};

pub const remove := fn(_: *mut platform.Table, key: keyring.Key) -> Result(void, platform.Failure) {
    let target := target_of(key);
    if credential_delete(&target[0], GENERIC, 0) == 0 {
        let number := code.last();
        if number != code.NOT_FOUND {
            return .error(.{ operation = .secret_remove, code = number });
        }
    }
};
