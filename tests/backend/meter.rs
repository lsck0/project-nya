//! `crates/nya_native/src/meter.rs`: which owner a thread counts for. The counts themselves are read in
//! `tests/scaling/` and `tests/frontend/`, whose allocator counts.

use std::panic::{AssertUnwindSafe, catch_unwind};

use harness::jobs::{Executor, ThreadExecutor};
use harness::meter::{Exemption, Owner, exempt_enter, owner_current, owner_enter};

#[test]
fn an_owner_ends_with_its_guard() {
    assert_eq!(owner_current(), Owner::Unowned);
    let outer = owner_enter(Owner::Check);
    {
        let _inner = owner_enter(Owner::Layout);
        assert_eq!(owner_current(), Owner::Layout);
        let _exempt = exempt_enter(Exemption::DirectoryEntries);
        assert_eq!(owner_current(), Owner::Exempt);
    }
    assert_eq!(owner_current(), Owner::Check);
    drop(outer);
    assert_eq!(owner_current(), Owner::Unowned);
}

#[test]
fn an_unwind_puts_the_owner_before_it_back() {
    let _outer = owner_enter(Owner::Load);
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        let _inner = owner_enter(Owner::Syntax);
        std::panic::resume_unwind(Box::new(()));
    }));
    assert!(unwound.is_err());
    assert_eq!(owner_current(), Owner::Load);
}

#[test]
fn a_job_works_for_its_spawners_owner() {
    let _owner = owner_enter(Owner::Fold);
    ThreadExecutor::new(3).run(Box::new(|spawner| {
        for _ in 0..8 {
            spawner.spawn(Box::new(|_| assert_eq!(owner_current(), Owner::Fold)));
        }
    }));
}
