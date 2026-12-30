//! The reserves behind the allocator of `nya`, `crates/nya_native/src/reserve.rs`, as a binary with another allocator
//! sees them: this one never draws on them. What they answer is tested in the file itself, and what the real `nya` does
//! when the machine refuses it memory in `tests/cli/executable.rs` and `tests/lsp/language_server.rs`.

use harness::reserve::{is_refused, refusal_aborted, refusal_take, report_begin, without};

/// More than the address space of a process.
const WANTED_BYTES: usize = 1 << 48;

/// A refusal stays with the caller that asked for it, and no thread keeps one for its next probe.
#[test]
fn a_binary_with_another_allocator_never_draws_on_the_reserves() {
    let is_given = || Vec::<u8>::new().try_reserve_exact(WANTED_BYTES).is_ok();
    assert!(!is_given());
    assert!(!without(is_given));
    let report = report_begin();
    assert!(!is_given());
    drop(report);
    assert!(!is_refused());
    assert_eq!(refusal_take(), None);
    assert_eq!(refusal_aborted("SIGABRT"), None);
}
