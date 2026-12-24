//! LibTomMath under LibTomCrypt, for `rsa` and `ecdsa` alone: a program that imports neither starts nothing.
scope big_numbers;

const log := scope "std/log";
const meta := scope "std/meta";
const tomcrypt := scope "tomcrypt";

/// LibTomCrypt keeps the library's functions in one table for the program, without a lock, so it is filled before
/// `main` starts a second thread.
#program.Startup
const big_numbers_begin := fn() {
    if tomcrypt.crypt_mp_init("LibTomMath") != tomcrypt.CRYPT_OK {
        meta.trap(.assert, "LibTomCrypt was built without LibTomMath, `LTM_DESC`");
    }
};

/// For a call whose input came from outside: everything but a full heap means the input is refused.
pub const accepted := fn(answer: c_int) -> Result(void, union { refused; out_of_memory; }) {
    if answer == tomcrypt.CRYPT_MEM {
        log.warn("LibTomCrypt found no memory");
        return .error(.out_of_memory);
    }
    if answer != tomcrypt.CRYPT_OK {
        log.debug("LibTomCrypt refused its input", .{ answer });
        return .error(.refused);
    }
};
