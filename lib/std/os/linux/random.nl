//! The kernel's random source, which cannot be seeded or replayed: `std/entropy` is the module over it.
scope random;

const code := scope "std/os/linux/code";

@c_import(.{ library = "c" })
const getrandom: fn(bytes: *mut u8, count: u64, flags: u32) -> s64;

/// Fills all of `bytes`, or zeroes them and fails, so no half-drawn key is left to be used.
pub const fill := fn(bytes: Slice(*mut u8)) -> Result(void, code.Refused) {
    let mut filled: u64 = 0;
    // The kernel answers short past 256 bytes and on a signal.
    while filled < bytes.count limit none {
        let rest := bytes[filled..];
        switch code.counted(getrandom(rest.start, rest.count, 0)) {
            case .value(count): {
                filled += count;
            };
            case .error(.refused(number)): {
                if number != code.INTERRUPTED {
                    for index in 0 .. bytes.count {
                        bytes[index] = 0;
                    }
                    return .error(.refused(number));
                }
            };
        }
    }
};
