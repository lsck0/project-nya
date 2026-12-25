use std::cell::Cell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use harness::invariant::{Broken, Invariants, Law, LawCheck, MEMORY_LAWS, Sample};
use harness::memory::{Memory, MemoryAccount, Unlimited, current_replace, scratch_with};
use harness::sim::Seed;

/// Items, each broken where it is negative.
type Items = [i32; ITEM_COUNT];

const ITEM_COUNT: usize = 100;
const SHARE: u64 = 8;

fn items_positive(items: &Items, sample: &Sample, broken: &mut Broken) {
    sample.each(items, |index, item| {
        if *item < 0 {
            broken.item(|| format!("item {index} is {item}"));
        }
    });
}

const POSITIVE: &[Law<Items>] = &[Law { name: "items.positive", check: LawCheck::Always(items_positive) }];

/// What the panic of a broken law says at the quiet point it stops, or the points read without one.
fn broken_message(invariants: &Invariants, items: &Items, points: u64) -> Result<u64, String> {
    for _ in 0..points {
        let checked = catch_unwind(AssertUnwindSafe(|| invariants.laws_check("test.point", items, POSITIVE)));
        if let Err(payload) = checked {
            return Err(payload.downcast_ref::<String>().expect("the panic has a message").clone());
        }
    }
    Ok(points)
}

#[test]
fn a_broken_law_reports_its_name_place_point_seed_and_items() {
    let mut items = [1; ITEM_COUNT];
    (items[3], items[40]) = (-1, -2);
    assert_eq!(
        broken_message(&Invariants::new(Seed(7), 1), &items, 1),
        Err("the invariant items.positive is broken at test.point\nquiet point 0 of seed 7, by 2: item 3 is -1; \
             item 40 is -2"
            .to_owned())
    );
}

#[test]
fn a_report_counts_every_broken_item_and_names_the_first_eight() {
    let message = broken_message(&Invariants::new(Seed(0), 1), &[-1; ITEM_COUNT], 1).expect_err("every item is broken");
    assert!(message.contains("by 100: "), "{message}");
    assert!(message.ends_with("item 7 is -1"), "{message}");
}

/// A sample that meets one broken item reads every item again, so the report names those outside the sample too.
#[test]
fn a_sample_that_meets_one_broken_item_reports_them_all() {
    let items = [-1; ITEM_COUNT];
    let message = broken_message(&Invariants::new(Seed(1), SHARE), &items, 1).expect_err("every item is broken");
    assert!(message.contains("by 100: item 0 is -1"), "{message}");
}

/// One broken item is met at the same quiet point in each run of a seed, whatever its place.
#[test]
fn samples_reach_every_item_and_replay_from_the_seed() {
    for index in 0..ITEM_COUNT {
        let mut items = [1; ITEM_COUNT];
        items[index] = -1;
        let met = |seed| broken_message(&Invariants::new(Seed(seed), SHARE), &items, 400);
        let message = met(2).expect_err("400 points of one item in eight reach every item");
        assert_eq!(met(2), Err(message));
    }
}

/// What the calls of a law's reader count, over a slice and over a map: one of each share, so no item outside the
/// sample costs its read.
#[test]
fn a_sample_reads_its_share_of_the_items_and_no_other() {
    struct Counted {
        slice: [u8; ITEM_COUNT],
        map: BTreeMap<usize, u8>,
        reads: [Cell<usize>; 2],
    }
    fn items_count(counted: &Counted, sample: &Sample, _: &mut Broken) {
        let count = |reads: &Cell<usize>| reads.set(reads.get() + 1);
        sample.each(&counted.slice, |_, _| count(&counted.reads[0]));
        sample.each(&counted.map, |index, (&key, _)| {
            assert_eq!(index, key, "the index is the item's own");
            count(&counted.reads[1]);
        });
    }
    let counted = Counted {
        slice: [0; ITEM_COUNT],
        map: (0..ITEM_COUNT).map(|key| (key, 0)).collect(),
        reads: [Cell::new(0), Cell::new(0)],
    };
    let laws = [Law { name: "items.counted", check: LawCheck::Always(items_count) }];
    let invariants = Invariants::new(Seed(3), SHARE);
    for _ in 0..SHARE {
        invariants.laws_check("test.point", &counted, &laws);
    }
    let least = SHARE as usize * (ITEM_COUNT / SHARE as usize);
    for reads in &counted.reads {
        assert!((least..=least + SHARE as usize).contains(&reads.get()), "{} items read", reads.get());
    }
}

#[test]
fn a_law_that_must_hold_once_is_met_once_it_did() {
    let laws = [
        Law { name: "count.ten", check: LawCheck::Sometimes(|count: &u32| *count == 10) },
        Law { name: "count.any", check: LawCheck::Sometimes(|_: &u32| true) },
    ];
    let invariants = Invariants::new(Seed(0), 1);
    assert!(invariants.laws_met().is_empty(), "no law was read");
    invariants.laws_check("test.point", &9, &laws);
    assert_eq!(invariants.laws_met(), ["count.any"].into());
    invariants.laws_check("test.point", &10, &laws);
    invariants.laws_check("test.point", &11, &laws);
    assert_eq!(invariants.laws_met(), ["count.any", "count.ten"].into(), "it held once");
}

/// The first line of what the laws of a memory say of `account`.
fn memory_law_broken(account: &MemoryAccount) -> Option<String> {
    let invariants = Invariants::new(Seed(0), 64);
    let payload = catch_unwind(AssertUnwindSafe(|| invariants.laws_check("test.point", account, MEMORY_LAWS))).err()?;
    let message = payload.downcast_ref::<String>().expect("the panic has a message");
    message.lines().next().map(str::to_owned)
}

#[test]
fn each_law_of_a_memory_names_what_breaks_it() {
    let whole = MemoryAccount { units_taken: 5, units_apart: 2, units_flagged: 3, units_unfound: 0, scopes_open: 0 };
    assert_eq!(memory_law_broken(&whole), None);
    let named = |law: &str| Some(format!("the invariant memory.{law} is broken at test.point"));
    assert_eq!(memory_law_broken(&MemoryAccount { units_taken: 6, ..whole }), named("units_add_up"));
    assert_eq!(memory_law_broken(&MemoryAccount { units_unfound: 1, ..whole }), named("free_units_are_found"));
    assert_eq!(memory_law_broken(&MemoryAccount { scopes_open: 1, ..whole }), named("no_scope_left_open"));
}

/// Its laws hold while spans are out, in a reservation and apart, and after they ended; a scope still open is found.
#[test]
fn a_memory_in_use_keeps_its_laws_until_a_scope_stays_open() {
    let memory = Memory::new(Box::new(Unlimited));
    let _entered = current_replace(Some(&memory));
    let spans = [memory.take(3), memory.take_apart(1 << 20), memory.take(1)];
    let account = memory.account();
    assert_eq!((account.units_taken, account.units_apart, account.units_flagged), (20, 16, 4));
    assert_eq!(memory_law_broken(&account), None);
    drop(spans);
    assert_eq!(memory.account(), MemoryAccount::default());
    let in_scope = scratch_with(|_| memory_law_broken(&memory.account()));
    assert_eq!(in_scope.as_deref(), Some("the invariant memory.no_scope_left_open is broken at test.point"));
    assert_eq!(memory_law_broken(&memory.account()), None);
}
