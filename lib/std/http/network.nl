//! Ranges of addresses: whom a proxy may speak for, and which addresses are public. A v4 host and its v6-mapped form
//! are one host here, since a socket reports either.
scope network;

const error := scope "std/error";
const io := scope "std/io";
const net := scope "std/net";
const text := scope "std/text";

const V4_PREFIX_BITS: u8 = 96;

/// `10.0.0.0/8`, as an IPv6 range whatever it was written as.
pub const Network := struct {
    bytes: u8[16];
    prefix_bits: u8;
};

pub const NetworkError := union {
    host_malformed;
    prefix_malformed;
    /// `10.0.0.1/8`: a bit set past the prefix, where the writer meant another network or another prefix.
    host_bits_set;
};

const v4_mapped := fn(octets: u8[4]) -> u8[16] {
    return .{ 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, octets[0], octets[1], octets[2], octets[3] };
};

const bytes_of := fn(host: net.Host) -> u8[16] {
    return switch host {
        case .v4(octets): { v4_mapped(octets) };
        case .v6(address): { address.bytes };
    };
};

/// Reads `10.0.0.0/8` and `2001:db8::/32`. A host alone is the range of itself.
pub const Network.parse := fn(source: String) -> Result(Network, NetworkError) {
    let (host_source, prefix_source) := switch text.cut(source, '/') {
        case .some((before, after)): { (before, .some(after)) };
        case .none: { (source, .none) };
    };
    let .value(host) := net.Host.parse(host_source) else {
        return .error(.host_malformed);
    };
    if let .v6(address) := host and address.zone != 0 {
        return .error(.host_malformed);
    }
    // How many bits the v6 form puts before the address.
    let bits_before: u8 = if host is .v4(_) { V4_PREFIX_BITS } else { 0 };
    let bits_max := 128 - bits_before;
    let mut prefix_bits := bits_max;
    if let .some(digits) := prefix_source {
        let .value(written) := u8.parse(digits) else {
            return .error(.prefix_malformed);
        };
        if written > bits_max {
            return .error(.prefix_malformed);
        }
        prefix_bits = written;
    }
    let network: Network = .{ bytes = bytes_of(host), prefix_bits = bits_before + prefix_bits };
    if network.bytes != masked(network.bytes, network.prefix_bits) {
        return .error(.host_bits_set);
    }
    return .value(network);
};

/// `bytes` with every bit past the first `prefix_bits` cleared.
const masked := fn(bytes: u8[16], prefix_bits: u8) -> u8[16] {
    let mut kept := bytes;
    for index in 0 .. kept.count {
        let bits_before := index * 8;
        if bits_before >= prefix_bits {
            kept[index] = 0;
        } else if prefix_bits - bits_before < 8 {
            let bits := prefix_bits - bits_before;
            kept[index] = kept[index] & ~(u8.maximum >> bits);
        }
    }
    return kept;
};

pub const Network.contains := fn(network: *Network, host: net.Host) -> b8 {
    return network.contains_bytes(bytes_of(host));
};

/// Whether the first `prefix_bits` bits of `bytes` are the network's: the whole bytes first, the first that differs ends
/// it, and then the bits of the byte that is only partly in the prefix. The network's own bits past it are 0, `parse`.
const Network.contains_bytes := fn(network: *Network, bytes: u8[16]) -> b8 {
    let bytes_whole := network.prefix_bits / 8;
    for index in 0 .. bytes_whole {
        if bytes[index] != network.bytes[index] {
            return false;
        }
    }
    let bits := network.prefix_bits % 8;
    if bits == 0 {
        return true;
    }
    let low_bits: u8 = 0xFF >> bits;
    return (bytes[bytes_whole] & ~low_bits) == network.bytes[bytes_whole];
};

pub const Network.format := fn(network: *Network, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    if network.prefix_bits >= V4_PREFIX_BITS and V4_MAPPED.contains_bytes(network.bytes) {
        let bytes := &network.bytes;
        let host: net.Host = .v4(.{ bytes[12], bytes[13], bytes[14], bytes[15] });
        out.write(f"{host}/{network.prefix_bits - V4_PREFIX_BITS}")!;
        return .{};
    }
    let host: net.Host = .v6(.{ bytes = network.bytes });
    out.write(f"{host}/{network.prefix_bits}")!;
};

/// The network a log keeps of a client, a v4 host's /24 and a v6 host's /48: it tells where trouble comes from and not
/// who it is.
pub const host_network := fn(host: net.Host) -> Network {
    let bytes := bytes_of(host);
    let prefix_bits: u8 = if V4_MAPPED.contains_bytes(bytes) { V4_PREFIX_BITS + 24 } else { 48 };
    return .{ bytes = masked(bytes, prefix_bits), prefix_bits };
};

const V4_MAPPED: Network = .{ bytes = v4_mapped(.{ 0, 0, 0, 0 }), prefix_bits = V4_PREFIX_BITS };
/// NAT64 and 6to4 carry a v4 address inside, by which they are judged.
const NAT64: Network = range("64:ff9b::/96");
const SIX_TO_FOUR: Network = range("2002::/16");

/// Read while compiling, so a mistake in the table is a compile error.
const range := fn(source: String) -> Network {
    let .value(network) := Network.parse(source) else {
        unreachable("the table names a range that is none");
    };
    return network;
};

/// What IANA's special-purpose registries reserve: this host, private and shared networks, loopback, link-local with
/// the metadata service of every cloud, protocols, documentation, benchmarks, multicast and what is not given out yet.
const NOT_PUBLIC: Network[30] = .{
    range("0.0.0.0/8"),
    range("10.0.0.0/8"),
    range("100.64.0.0/10"),
    range("127.0.0.0/8"),
    range("169.254.0.0/16"),
    range("172.16.0.0/12"),
    range("192.0.0.0/24"),
    range("192.0.2.0/24"),
    range("192.88.99.0/24"),
    range("192.168.0.0/16"),
    range("198.18.0.0/15"),
    range("198.51.100.0/24"),
    range("203.0.113.0/24"),
    range("224.0.0.0/4"),
    range("240.0.0.0/4"),
    // The old v4-compatible form, `::` and `::1` among it.
    range("::/96"),
    // NAT64 of a local network, whose addresses inside are its own.
    range("64:ff9b:1::/48"),
    range("100::/64"),
    range("100:0:0:1::/64"),
    range("2001::/32"),
    range("2001:2::/48"),
    range("2001:10::/28"),
    range("2001:db8::/32"),
    range("3fff::/20"),
    range("5f00::/16"),
    range("fc00::/7"),
    range("fe80::/10"),
    range("fec0::/10"),
    range("ff00::/8"),
    range("::ffff:0:0:0/96"),
};

/// Whether the host is public unicast. What a program is told to fetch by somebody else goes only to such an address,
/// or it is a way into the network the program stands in.
pub const is_public := fn(host: net.Host) -> b8 {
    let bytes := bytes_of(host);
    if NAT64.contains_bytes(bytes) {
        return is_public(.v4(.{ bytes[12], bytes[13], bytes[14], bytes[15] }));
    }
    if SIX_TO_FOUR.contains_bytes(bytes) {
        return is_public(.v4(.{ bytes[2], bytes[3], bytes[4], bytes[5] }));
    }
    for reserved in NOT_PUBLIC {
        if reserved.contains_bytes(bytes) {
            return false;
        }
    }
    return true;
};
