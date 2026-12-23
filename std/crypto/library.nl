//! What the answers of LibTomCrypt mean where a call cannot fail. `big_numbers` has the calls that can.
scope library;

const log := scope "std/log";
const meta := scope "std/meta";
const tomcrypt := scope "tomcrypt";

/// For a call that fails only on a null pointer or a state never begun, neither of which `std/crypto` hands it. Going
/// on with what a failed one left would be worse than ending, so no build leaves this out.
pub const done := fn(answer: c_int) {
    if answer != tomcrypt.CRYPT_OK {
        log.error("LibTomCrypt failed", .{ answer });
        meta.trap(.assert, "a LibTomCrypt call that cannot fail failed");
    }
};
