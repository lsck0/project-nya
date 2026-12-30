//! What a processor says of itself without asking the system.
scope processor;

const build := scope "std/build";
const convert := scope "std/convert";
const math := scope "std/math";

const EXTENDED_LEAF_MAX: u32 = 0x80000000;
const BRAND_LEAF_FIRST: u32 = 0x80000002;
const BRAND_LEAF_LAST: u32 = 0x80000004;

/// Three leaves of four registers of four characters.
const BRAND_BYTES: u64 = 48;

const leaf_read := fn(leaf: u32) -> u32[4] {
    let (first, second, third, fourth) := asm(.x86_64)[
        in eax = leaf,
        in ecx = 0,
        out first: u32 = eax,
        out second: u32 = ebx,
        out third: u32 = ecx,
        out fourth: u32 = edx,
    ] { "cpuid" };
    return .{ first, second, third, fourth };
};

/// Writes the marketing name, else the architecture, and returns its length. Intel pads the name with spaces before it,
/// AMD with spaces behind it.
pub const name := fn(into: Slice(*mut u8)) -> u64 {
    return switch build.target.arch {
        case .x86_64: {
            if leaf_read(EXTENDED_LEAF_MAX)[0] < BRAND_LEAF_LAST {
                return text_write("x86_64".bytes(), into);
            }
            let mut brand: u8[BRAND_BYTES] = .{};
            for leaf in 0 .. BRAND_LEAF_LAST - BRAND_LEAF_FIRST + 1 {
                let registers := leaf_read(BRAND_LEAF_FIRST + leaf);
                for index in u64.(0) .. 16 {
                    brand[leaf * 16 + index] = convert.truncate(u8, registers[index / 4] >> (8 * (index % 4)));
                }
            }
            // It ends at a zero where it is shorter than its room.
            let mut count: u64 = 0;
            while count < BRAND_BYTES and brand[count] != 0 limit iterations BRAND_BYTES {
                count += 1;
            }
            if count == 0 { text_write("x86_64".bytes(), into) } else { text_write(brand[..count], into) }
        };
        case .aarch64: { text_write("aarch64".bytes(), into) };
        case .riscv64: { text_write("riscv64".bytes(), into) };
        case .wasm64: { text_write("wasm64".bytes(), into) };
    };
};

/// Copies what fits and returns how much that is.
pub const text_write := fn(bytes: Slice(*u8), into: Slice(*mut u8)) -> u64 {
    let count := math.min(bytes.count, into.count);
    for index in 0 .. count {
        into[index] = bytes[index];
    }
    return count;
};
