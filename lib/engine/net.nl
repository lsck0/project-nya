//! How a program that plays with others is started, and the text a friend joins by. The connection itself is
//! `std/net/transport`, and what goes over it `engine/replicate`.
//!
//! ```nya
//! const Options := struct {
//!     #cli.Flatten.{ section = "Multiplayer" }
//!     net: net.Flags = .{};
//!     level: String = "meadow";
//! };
//! let options := cli.parse(Options);
//! let launch := net.resolve(&options.net)!;
//! launch.report();
//! ```
scope net;

const convert := scope "std/convert";
const error := scope "std/error";
const identity := scope "std/net/identity";
const io := scope "std/io";
const iter := scope "std/iter";
const log := scope "std/log";
const math := scope "std/math";
const text := scope "std/text";
const time := scope "std/time";
const transport := scope "std/net/transport";

pub const PORT_DEFAULT: u16 = 27015;
pub const NAME_DEFAULT := "player";
/// The network a program has without a store: datagrams over the internet.
pub const INTERNET := "udp";

const ADDRESS_BYTES_MAX: u64 = 127;
const LATENCY_MOST: time.Duration = time.seconds(5);

/// What a player or an operator may say on the command line. A field that is not given leaves the choice to the
/// program.
pub const Flags := struct {
    /// Run as a host without a window or a player of its own.
    server: b8 = false;
    /// Join the host at this address: a name, an IP address, or an account of the network in use.
    connect: ?String = .none;
    /// The port to join, or to host on.
    port: u16 = PORT_DEFAULT;
    /// What other players see.
    name: ?String = .none;
    /// The most players at once.
    max_players: u32 = transport.PEERS_MAX;
    /// Let others join this game on a port, 0 for any that is free.
    listen: ?u16 = .none;
    /// The seed of a world that is made up.
    seed: ?u64 = .none;
    /// The only host to talk to, by its key's 64 digits.
    server_key: ?String = .none;
    /// Admit only the players with these keys. Once for each.
    allow_key: Slice(*String) = .{};
    /// Admit only these accounts of the network in use. Once for each.
    allow_account: Slice(*u64) = .{};
    /// Which network to play over.
    network: String = INTERNET;
    /// Make the network worse on purpose: this much later.
    net_latency: time.Duration = .{};
    /// And later by up to this much more.
    net_jitter: time.Duration = .{};
    /// Lose this share of the packets, 0 to 1.
    net_loss: f64 = 0.0;
    /// Deliver this share twice.
    net_duplicates: f64 = 0.0;
    /// Deliver this share out of order.
    net_reordered: f64 = 0.0;
};

/// What the program adds to the flags.
pub const Known := struct {
    /// Networks beside the internet that this program has a `transport.Carrier` for: `steam`.
    networks: Slice(*String) = .{};
};

pub const Role := union {
    /// A game of one's own, others may join it when `Launch.listen` is there.
    alone;
    /// A host without a player.
    dedicated;
    client: Target;
};

/// Where a host is.
pub const Target := struct {
    network: String = INTERNET;
    /// Empty when whoever carries the invitation knows the way, a friends list.
    address: String;
    port: u16 = PORT_DEFAULT;
    /// The host's key, which only the internet needs: a store's network vouches for its accounts.
    key: ?identity.PublicKey = .none;
};

/// The flags with what they mean together settled.
pub const Launch := struct {
    role: Role = .alone;
    listen: ?u16 = .none;
    network: String = INTERNET;
    name: String = NAME_DEFAULT;
    /// Whether the name was given, so a program may put a saved one in place of the default.
    is_named: b8 = false;
    players_max: u32 = transport.PEERS_MAX;
    seed: ?u64 = .none;
    allowed: identity.Allowlist = .{};
    conditions: transport.Conditions = .{};
};

/// Why the program does not start: a typo stops it, rather than open a host to everyone or join another.
pub const LaunchError := union {
    /// The flag, and what is wrong with it.
    invalid: struct { flag: String; why: String; };
};

/// As a wrong flag of the program's own.
pub const LaunchError.exit_code: u8 = 64;

pub const LaunchError.format := fn(
    failure: *LaunchError,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *failure {
        case .invalid(what): { out.write(f"-{what.flag}: {what.why}")!; };
    }
};

const invalid := fn(flag: String, why: String) -> LaunchError {
    return .invalid(.{ flag, why });
};

pub const resolve := fn(flags: *Flags, known: Known = .{}) -> Result(Launch, LaunchError) {
    let mut launch: Launch = .{ network = flags.network, seed = flags.seed, listen = flags.listen };
    if flags.network != INTERNET and not (known.networks |> iter.any(fn[flags](network) *network == flags.network)) {
        return .error(invalid("network", "the program knows no such network"));
    }
    if flags.port == 0 {
        return .error(invalid("port", "a port is 1 to 65535"));
    }
    if flags.max_players == 0 or flags.max_players > transport.PEERS_MAX {
        return .error(invalid("max_players", f"1 to {transport.PEERS_MAX} may play"));
    }
    launch.players_max = flags.max_players;
    if let .some(name) := flags.name {
        launch.name = name;
        launch.is_named = true;
    }
    launch.allowed = allowed_read(flags)!;
    launch.conditions = .{
        latency = flags.net_latency,
        jitter = flags.net_jitter,
        loss = flags.net_loss,
        duplicates = flags.net_duplicates,
        reordered = flags.net_reordered,
    };
    if not launch.conditions.is_valid() or flags.net_latency > LATENCY_MOST or flags.net_jitter > LATENCY_MOST {
        return .error(
            invalid("net_latency", "a bad network has shares of 0 to 1 and at most 5 s of latency and jitter"),
        );
    }
    let mut key: ?identity.PublicKey = .none;
    if let .some(digits) := flags.server_key {
        key = identity.key_parse(digits);
        if key is .none {
            return .error(invalid("server_key", "a key is 64 hexadecimal digits"));
        }
    }
    if flags.server {
        if flags.connect is .some(_) {
            log.warn("a host joins nobody, so `-connect` is ignored", .{});
        }
        launch.role = .dedicated;
        launch.listen = .some(flags.listen.or(flags.port));
    } else if let .some(address) := flags.connect {
        if not is_address(address) or address.count == 0 {
            return .error(invalid("connect", "no host has such an address"));
        }
        if key is .some(_) and flags.network != INTERNET {
            return .error(invalid("server_key", "only a host on the internet has a key"));
        }
        launch.role = .client(.{ network = flags.network, address, port = flags.port, key });
        launch.listen = .none;
    }
    return .value(launch);
};

const allowed_read := fn(flags: *Flags) -> Result(identity.Allowlist, LaunchError) {
    let mut allowed: identity.Allowlist = .{};
    if flags.allow_key.count + flags.allow_account.count == 0 {
        return .value(allowed);
    }
    // Closed before the first entry is read, so no mistake below leaves the door open.
    allowed.close();
    for digits in flags.allow_key {
        let .some(key) := identity.key_parse(*digits) else {
            return .error(invalid("allow_key", "a key is 64 hexadecimal digits"));
        };
        if allowed.add(key) is .error(_) {
            return .error(invalid("allow_key", f"a list has {identity.ALLOWED_MAX} players at most"));
        }
    }
    for account in flags.allow_account {
        if flags.network == INTERNET or *account == 0 {
            return .error(invalid("allow_account", "accounts belong to a store's network, name it with `-network`"));
        }
        if allowed.add(identity.account_key(flags.network, *account)) is .error(_) {
            return .error(invalid("allow_account", f"a list has {identity.ALLOWED_MAX} players at most"));
        }
    }
    return .value(allowed);
};

/// Letters, digits and what stands in a host's name or an IP address.
const is_address := fn(address: String) -> b8 {
    if address.count > ADDRESS_BYTES_MAX {
        return false;
    }
    for byte in address.bytes() {
        if not (text.is_letter(*byte) or text.is_digit(*byte) or *byte == '.' or *byte == '-' or *byte == ':') {
            return false;
        }
    }
    return true;
};

/// What the program starts as, the first lines of a host's log.
pub const Launch.report := fn(launch: *Launch) {
    if not launch.conditions.is_clean() {
        log.warn("playing over a bad network on purpose", .{ conditions = f"{launch.conditions:?}" });
    }
    switch launch.role {
        case .client(target): {
            log.info(
                "joining a host",
                .{
                    network = target.network,
                    address = target.address,
                    port = target.port,
                    is_pinned = target.key is .some(_),
                },
            );
        };
        case .dedicated: {
            log.info("hosting without a player", .{ port = launch.listen, players = launch.players_max });
        };
        case .alone: {
            if launch.listen is .some(_) {
                log.info("playing, and others may join", .{ port = launch.listen, players = launch.players_max });
            } else {
                log.info("playing alone", .{});
            }
        };
    }
    if launch.allowed.is_closed {
        log.info("only the listed players may join", .{ listed = launch.allowed.keys.count });
    }
};

/// The endpoint's options for this launch. The caller adds its identity.
pub const Launch.transport_options := fn(launch: *Launch) -> transport.Options {
    let pinned := if let .client(target) := launch.role { target.key } else { .none };
    return .{
        name = if launch.role is .client(_) { "client" } else { "host" },
        port = launch.listen.or(0),
        host_key = pinned,
        peers_max = math.min(launch.players_max, transport.PEERS_MAX),
        conditions = launch.conditions,
    };
};

// INVITATIONS

const INVITATION := "nya1";
/// Of `nya1:udp:<address>:<port>:<key>`.
pub const INVITATION_BYTES_MAX: u64 = 4 + 1 + 16 + 1 + ADDRESS_BYTES_MAX + 1 + 5 + 1 + identity.KEY_DIGITS;
const NETWORK_BYTES_MAX: u64 = 16;

pub const InvitationError := union {
    /// No store name, address or port an invitation can hold.
    not_writable;
};

/// The text a friend's program joins by. It stands in chats and friends lists, and some cut it: Discord at 128 bytes,
/// so a host there leaves the address to it. In `context.temporary`.
pub const Target.invitation := fn(target: *Target) -> Result(String, InvitationError) {
    let is_writable := target.port != 0 and is_address(target.address) and is_network(target.network)
        and (target.address.count > 0 or target.network == INTERNET)
        and (target.key is .none or target.network == INTERNET);
    if not is_writable {
        return .error(.not_writable);
    }
    let start := f"{INVITATION}:{target.network}:{target.address}:{target.port}";
    return .value(if let .some(key) := &target.key { f"{start}:{identity.key_text(key)}" } else { start });
};

const is_network := fn(network: String) -> b8 {
    if network.count == 0 or network.count > NETWORK_BYTES_MAX {
        return false;
    }
    for byte in network.bytes() {
        if not (text.is_lower(*byte) or text.is_digit(*byte)) {
            return false;
        }
    }
    return true;
};

/// Reads an invitation. Every byte came from somebody else, so what is not understood whole is refused and nothing in
/// it is put right. The texts are views into `source`.
pub const invitation_read := fn(source: String, known: Known = .{}) -> ?Target {
    if source.count > INVITATION_BYTES_MAX {
        return .none;
    }
    let (word, after_word) := text.cut(source, ':')?;
    let (network, rest) := text.cut(after_word, ':')?;
    let is_known := network == INTERNET or known.networks |> iter.any(fn[network](one) *one == network);
    if word != INVITATION or not is_known {
        return .none;
    }
    // From the right, since an IPv6 address has colons of its own.
    let mut target: Target = .{ network, address = "" };
    let (before, last) := cut_last(rest, ':')?;
    let mut place := rest;
    if last.count == identity.KEY_DIGITS {
        let key := identity.key_parse(last)?;
        if network != INTERNET {
            return .none;
        }
        target.key = .some(key);
        place = before;
    }
    let (address, port) := cut_last(place, ':')?;
    target.address = address;
    target.port = port_read(port)?;
    let has_address := address.count > 0 or network == INTERNET;
    return if is_address(address) and has_address { .some(target) } else { .none };
};

const cut_last := fn(source: String, separator: u8) -> ?(String, String) {
    let bytes := source.bytes();
    for back in 1 ..= bytes.count {
        let at := bytes.count - back;
        if bytes[at] == separator {
            return .some((source[0 .. at], source[at + 1 .. source.count]));
        }
    }
    return .none;
};

/// One to five digits, 1 to 65535.
const port_read := fn(digits: String) -> ?u16 {
    if digits.count == 0 or digits.count > 5 {
        return .none;
    }
    let mut port: u32 = 0;
    for byte in digits.bytes() {
        if not text.is_digit(*byte) {
            return .none;
        }
        port = port * 10 + u32.(*byte - '0');
    }
    let .some(number) := convert.checked(u16, port) else {
        return .none;
    };
    return if number == 0 { .none } else { .some(number) };
};
