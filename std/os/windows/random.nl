//! The random source of Windows, which cannot be seeded or replayed: `std/entropy` is the module over it.
scope random;

const code := scope "std/os/windows/code";
const convert := scope "std/convert";
const math := scope "std/math";

/// Asks for the system's own generator, so no provider is opened and closed around a call.
const USE_SYSTEM_GENERATOR: u32 = 2;

@c_import(.{ library = "bcrypt", symbol = "BCryptGenRandom" })
const b_crypt_gen_random: fn(provider: ?*u8, bytes: *mut u8, count: u32, flags: u32) -> s32;

/// Fills all of `bytes`, or zeroes them and fails, so no half-drawn key is left to be used.
pub const fill := fn(bytes: Slice(*mut u8)) -> Result(void, code.Refused) {
    let mut filled: u64 = 0;
    while filled < bytes.count limit none {
        let rest := bytes[filled..];
        let count := math.min(rest.count, u32.maximum);
        // A status, negative on failure, and not the thread's last error.
        let status := b_crypt_gen_random(.none, rest.start, convert.exact(u32, count), USE_SYSTEM_GENERATOR);
        if status < 0 {
            for index in 0 .. bytes.count {
                bytes[index] = 0;
            }
            return .error(.refused(status));
        }
        filled += count;
    }
};
