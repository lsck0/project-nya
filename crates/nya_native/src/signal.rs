//! The signal handler of the crash funnel, COMPILER_SPEC, The crash funnel, its C half in `signal.c`.

use std::ffi::{CStr, c_char, c_int};
use std::io;

use crate::reserve::{ThreadStop, unanswered_take};

// `signal.c`, built by `build.rs`. Every one is safe to call: none takes a pointer or asks anything of its caller.
unsafe extern "C" {
    safe fn nya_signals_watch(refused_bytes_take: extern "C" fn() -> usize) -> c_int;
    safe fn nya_signals_release();
    safe fn nya_signal_wait(refused_bytes: &mut usize) -> c_int;
    safe fn nya_signal_name(number: c_int) -> *const c_char;
    safe fn nya_process_exit(code: c_int) -> !;
}

/// While it lives, a signal that would end the process, from LLVM, lld or an overflowed stack, stops its thread for
/// good and wakes `signal_wait`, COMPILER_SPEC, The crash funnel. Dropped, it puts the handlers of before back.
pub struct SignalWatch {
    _installed: (),
}

impl SignalWatch {
    pub fn install() -> io::Result<Self> {
        // The first call may look for the arena, which a handler must not.
        let _outlived = unanswered_take();
        match nya_signals_watch(unanswered_take) {
            0 => Ok(Self { _installed: () }),
            error => Err(io::Error::from_raw_os_error(error)),
        }
    }
}

impl Drop for SignalWatch {
    fn drop(&mut self) {
        nya_signals_release();
    }
}

/// Blocks the calling thread, one of its own, until a signal stops another under a `SignalWatch`; `None` when the
/// wait itself fails.
pub fn signal_wait() -> Option<ThreadStop> {
    let mut refused_bytes = 0;
    let name = nya_signal_name(nya_signal_wait(&mut refused_bytes));
    if name.is_null() {
        return None;
    }
    // SAFETY: `nya_signal_name` returns null or a string literal, NUL-terminated and live for the process.
    let signal = unsafe { CStr::from_ptr(name) }.to_str().ok()?;
    Some(ThreadStop { signal, refused_bytes })
}

/// Ends the process with `code` and runs no exit handler, since a stopped thread may be inside what one tears down.
pub fn process_exit(code: u8) -> ! {
    nya_process_exit(c_int::from(code))
}
