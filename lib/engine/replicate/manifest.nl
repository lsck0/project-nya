//! What a player must share with a host to play there: the build, the assets and every mod. The greeting carries it,
//! and a host that differs says in what, so a player knows which mod to update.
//!
//! Every mod counts, one that changes the colours as much as one that changes the rules: that it changes only colours
//! would be the mod's own word, and a cheat would say so too.
scope manifest;

const chat := scope "engine/replicate/chat";
const error := scope "std/error";
const hash := scope "std/crypto/hash";
const io := scope "std/io";
const slice := scope "std/slice";
const text := scope "std/text";

pub const ENTRIES_MAX: u64 = 256;

/// In the order they are compared, so another build is named before what follows from it.
pub const Kind := enum u8 { build; assets; mod; };

pub const Entry := struct {
    kind: Kind;
    name: String;
    version: String = "";
    /// SHA-256 of its bytes, zeros for a build, whose version is all of it.
    digest: u8[32] = .{};
};

/// The first thing in which two sides differ, as the host sees it.
pub const Mismatch := union {
    /// The host has it and the player does not.
    missing: Entry;
    /// The player has it and the host does not.
    extra: Entry;
    version: struct { host: Entry; player: Entry; };
    /// One name and version, and other bytes.
    content: Entry;
};

/// The names in it came from another machine, so each is shown as a line of chat is, and no longer than a name.
pub const Mismatch.format := fn(
    mismatch: *Mismatch,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *mismatch {
        case .missing(entry): {
            out.write(f"the host needs the {entry.kind} `{shown(entry.name)}` {shown(entry.version)}")!;
        };
        case .extra(entry): { out.write(f"the host does not have the {entry.kind} `{shown(entry.name)}`")!; };
        case .version(both): {
            out.write(f"the {both.host.kind} `{shown(both.host.name)}` is {shown(both.host.version)} at the host")!;
            out.write(f" and {shown(both.player.version)} here")!;
        };
        case .content(entry): {
            out.write(f"the {entry.kind} `{shown(entry.name)}` {shown(entry.version)} has other contents")!;
        };
    }
};

const shown := fn(name: String) -> chat.Name {
    return chat.cleaned(chat.NAME_BYTES_MAX, name);
};

const is_before := fn(left: *Entry, right: *Entry) -> b8 {
    return if left.kind == right.kind { left.name < right.name } else { left.kind < right.kind };
};

/// Puts a manifest in the order `compare` reads it in.
pub const sort := fn(entries: Slice(*mut Entry)) {
    slice.sort_by(entries, is_before);
};

/// Whether no entry stands twice and all stand in order: what a stranger's list has to be before it is compared.
pub const is_sorted := fn(entries: Slice(*Entry)) -> b8 {
    for index in 1 .. entries.count {
        if not is_before(&entries[index - 1], &entries[index]) {
            return false;
        }
    }
    return entries.count <= ENTRIES_MAX;
};

pub const compare := fn(host: Slice(*Entry), player: Slice(*Entry)) -> ?Mismatch
requires is_sorted(host) and is_sorted(player)
{
    for index in 0 .. host.count {
        if index >= player.count or is_before(&host[index], &player[index]) {
            return .some(.missing(host[index]));
        }
        if is_before(&player[index], &host[index]) {
            return .some(.extra(player[index]));
        }
        if host[index].version != player[index].version {
            return .some(.version(.{ host = host[index], player = player[index] }));
        }
        if host[index].digest != player[index].digest {
            return .some(.content(host[index]));
        }
    }
    return if player.count > host.count { .some(.extra(player[host.count])) } else { .none };
};

/// All of it as one number, for a log line or a list of hosts: hosts with the same one take the same players.
pub const digest := fn(entries: Slice(*Entry)) -> hash.Digest(32) {
    let mut hasher := hash.Sha256.create();
    hasher.write("nya replicate manifest 1".bytes());
    for entry in entries {
        hasher.write(f"{entry.kind} {entry.name.count} {entry.name} {entry.version.count} {entry.version}".bytes());
        hasher.write(entry.digest[..]);
    }
    return hasher.finish();
};
