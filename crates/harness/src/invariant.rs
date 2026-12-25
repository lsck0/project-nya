//! Live invariants, COMPILER_SPEC, Live invariants: loose laws of the whole running state, read at the quiet points a
//! run already has.
//!
//! 1. A crate names its laws in one const table of `Law`s.
//! 2. `Invariants::laws_check` reads the table at a quiet point, each law over the items `Sample` takes there.
//! 3. A broken law is read again over every item, so the panic, which the crash funnel reports, names them all.
//! 4. `Invariants::laws_met` names, at a run's end, the laws that must hold once and did: a run without one of them did
//!    not reach the state the other laws are about.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::jobs::lock;
use crate::log::Level;
use crate::memory::MemoryAccount;
use crate::sim::{Seed, draw_hash};

/// Of how many items one is read at each quiet point of a real run: all of them but in a release build.
pub const BUILD_ITEM_SHARE: u64 = if cfg!(debug_assertions) { 1 } else { 64 };
/// How many broken items a report names.
const BROKEN_ITEMS_NAMED: usize = 8;

/// The names of what a law found broken, as many as the report shows.
#[derive(Debug, Default)]
pub struct Broken {
    named: Vec<String>,
    pub count: u64,
}

impl Broken {
    /// Notes one broken item; `name` runs only for an item the report shows.
    pub fn item<Name>(&mut self, name: Name)
    where
        Name: FnOnce() -> String,
    {
        self.count += 1;
        if self.named.len() < BROKEN_ITEMS_NAMED {
            self.named.push(name());
        }
    }
}

/// How a law is held against a state: an `Always` law is broken by one item at one quiet point, a `Sometimes` law holds
/// at one quiet point of a run at least.
pub enum LawCheck<State> {
    Always(fn(&State, &Sample, &mut Broken)),
    Sometimes(fn(&State) -> bool),
}

/// One law of a crate's table.
pub struct Law<State> {
    pub name: &'static str,
    pub check: LawCheck<State>,
}

/// The items one law reads at one quiet point: every `share`th, from an offset that moves with the point, so the points
/// of a run add up to every item.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sample {
    offset: u64,
    share: u64,
}

impl Sample {
    /// Every item.
    pub const WHOLE: Self = Self { offset: 0, share: 1 };

    /// Runs `read` on each item it takes of `items` and that item's index, and on no other: `Copy` admits a slice or a
    /// map as it stands and no iterator, whose own steps would run for the items it passes over too.
    pub fn each<Items, Read>(&self, items: Items, mut read: Read)
    where
        Items: IntoIterator + Copy,
        Read: FnMut(usize, Items::Item),
    {
        let taken = items.into_iter().enumerate().skip(self.offset as usize).step_by(self.share as usize);
        taken.for_each(|(index, item)| read(index, item));
    }
}

/// The laws' reader for one run, which reads one of `share` items at each quiet point. `met` holds the laws that must
/// hold once and did.
#[derive(Debug)]
pub struct Invariants {
    seed: Seed,
    share: u64,
    points: AtomicU64,
    met: Mutex<BTreeSet<&'static str>>,
}

impl Invariants {
    pub fn new(seed: Seed, share: u64) -> Self {
        assert!(share > 0, "a sample of one in {share} items");
        Self { seed, share, points: AtomicU64::new(0), met: Mutex::default() }
    }

    /// Holds `state` to `laws` at the quiet point `place`, never inside a change of the state. A law broken by an item
    /// of its sample is read again over every item, so the report names those outside the sample too. The panic's first
    /// line names the law and the place alone, by which `crash::catch_once` knows a law that stays broken.
    #[track_caller]
    pub fn laws_check<State>(&self, place: &'static str, state: &State, laws: &[Law<State>]) {
        let point = self.points.fetch_add(1, Ordering::Relaxed);
        for (index, law) in laws.iter().enumerate() {
            let check = match law.check {
                LawCheck::Always(check) => check,
                LawCheck::Sometimes(holds) => {
                    if !lock(&self.met).contains(law.name) && holds(state) {
                        lock(&self.met).insert(law.name);
                    }
                    continue;
                }
            };
            let offset = draw_hash(self.seed, point, index as u64) % self.share;
            let mut broken = Broken::default();
            check(state, &Sample { offset, share: self.share }, &mut broken);
            if broken.count == 0 {
                continue;
            }
            let mut every = Broken::default();
            check(state, &Sample::WHOLE, &mut every);
            crate::log!(Level::Error, "invariant.broken", text = law.name);
            panic!(
                "the invariant {} is broken at {place}\nquiet point {point} of seed {}, by {}: {}",
                law.name,
                self.seed.0,
                every.count,
                every.named.join("; ")
            );
        }
    }

    pub fn laws_met(&self) -> BTreeSet<&'static str> {
        lock(&self.met).clone()
    }
}

// ------------------------------------------------------------------------------------------------- laws of the memory

/// The laws of a platform's memory, read at a point where the calling thread is in no scope of scratch.
pub const MEMORY_LAWS: &[Law<MemoryAccount>] = &[
    Law { name: "memory.units_add_up", check: LawCheck::Always(units_add_up) },
    Law { name: "memory.free_units_are_found", check: LawCheck::Always(free_units_are_found) },
    Law { name: "memory.no_scope_left_open", check: LawCheck::Always(no_scope_left_open) },
];

/// Each unit taken is flagged in a reservation or in a mapping of its own, and is no longer once it was given back.
fn units_add_up(account: &MemoryAccount, _: &Sample, broken: &mut Broken) {
    let MemoryAccount { units_taken, units_apart, units_flagged, .. } = *account;
    if units_taken != units_apart + units_flagged {
        broken.item(|| format!("{units_taken} units taken, {units_flagged} flagged and {units_apart} apart"));
    }
}

fn free_units_are_found(account: &MemoryAccount, _: &Sample, broken: &mut Broken) {
    if account.units_unfound > 0 {
        broken.item(|| format!("{} free units that no take finds", account.units_unfound));
    }
}

fn no_scope_left_open(account: &MemoryAccount, _: &Sample, broken: &mut Broken) {
    if account.scopes_open > 0 {
        broken.item(|| format!("{} scopes open", account.scopes_open));
    }
}
