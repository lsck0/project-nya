//! The sharded name interner of `crates/harness/src/intern.rs`: one id per distinct name at any thread count, every
//! name read back without a lock, and the counters it records into the trace; the type pool beside it, the same.

use std::collections::BTreeMap;
use std::sync::Arc;

use harness::crash::PanicRecord;
use harness::intern::{NameId, NameInterner, TypeId, TypePool};
use harness::jobs::{Executor, SimulatedExecutor, ThreadExecutor, map};
use harness::log::Level;
use harness::sim::{Random, Seed, SeededTest, seeded_run};
use harness::trace::{EventKind, Trace};

use crate::trace::session_counting;

const VOCABULARY_SIZE: usize = 6000;
const DRAW_COUNT: usize = 60_000;
const BATCH_COUNT: usize = 64;
const RACE_JOB_COUNT: usize = 32;
const CORPUS_SEED: Seed = Seed(0x0069_6e74);
const LONG_NAME_BYTES: usize = 70_000;

/// Distinct names of every shape: empty, one byte, non-ASCII, and one of 70 000 bytes.
fn vocabulary() -> Vec<String> {
    let mut random = Random::from_seed(CORPUS_SEED);
    let mut names: Vec<String> =
        vec![String::new(), "a".into(), "ü".into(), "名前".into(), "x".repeat(LONG_NAME_BYTES)];
    while names.len() < VOCABULARY_SIZE {
        let stem_length = random.below(24) as usize;
        let stem: String = (0..stem_length).map(|_| char::from(b'a' + random.below(26) as u8)).collect();
        names.push(format!("{stem}_{}", names.len()));
    }
    names
}

/// `DRAW_COUNT` names from `vocabulary`, the first tenth of it drawn ten times as often, cut into batches.
fn batches(vocabulary: &[String]) -> Vec<Vec<String>> {
    let mut random = Random::from_seed(CORPUS_SEED);
    let common = vocabulary.len() as u64 / 10;
    let draws: Vec<String> = (0..DRAW_COUNT)
        .map(|_| {
            let bound = if random.below(2) == 0 { common } else { vocabulary.len() as u64 };
            vocabulary[random.below(bound) as usize].clone()
        })
        .collect();
    draws.chunks(DRAW_COUNT / BATCH_COUNT).map(<[String]>::to_vec).collect()
}

fn intern_batches(
    executor: &dyn Executor,
    interner: &Arc<NameInterner>,
    batches: Vec<Vec<String>>,
) -> Vec<Vec<(String, NameId)>> {
    let shared = interner.clone();
    let work = Arc::new(move |batch: Vec<String>| {
        batch.into_iter().map(|name| (name.clone(), shared.intern(&name))).collect::<Vec<_>>()
    });
    map(executor, batches, work).into_iter().map(|result| result.expect("no interning job panics")).collect()
}

/// Every interned name has one id, the ids are exactly `0..distinct` and each reads back its name, both here and
/// through `names_by_spelling`; returns each spelling's id.
fn mapping_check(interner: &NameInterner, results: &[Vec<(String, NameId)>], context: &str) -> BTreeMap<String, u32> {
    let mut ids: BTreeMap<String, u32> = BTreeMap::new();
    for (name, id) in results.iter().flatten() {
        let first = *ids.entry(name.clone()).or_insert(id.0);
        assert_eq!(first, id.0, "{context}: `{}` got two ids", name.escape_debug());
    }
    let mut taken = vec![false; ids.len()];
    for (name, &id) in &ids {
        let slot = taken.get_mut(id as usize).unwrap_or_else(|| panic!("{context}: id {id} is past {}", ids.len()));
        assert!(!*slot, "{context}: id {id} names two names");
        *slot = true;
        assert_eq!(interner.name(NameId(id)), name, "{context}: id {id} reads back another name");
    }
    assert_eq!(interner.name_count(), ids.len() as u64, "{context}");
    let by_spelling: Vec<(String, u32)> =
        interner.names_by_spelling().into_iter().map(|(name, id)| (name.to_owned(), id.0)).collect();
    let expected: Vec<(String, u32)> = ids.iter().map(|(name, &id)| (name.clone(), id)).collect();
    assert_eq!(by_spelling, expected, "{context}");
    ids
}

#[test]
fn intern_gives_one_id_per_distinct_name_at_1_2_and_8_threads() {
    let vocabulary = vocabulary();
    for threads in [1, 2, 8] {
        let executor = ThreadExecutor::new(threads);
        let interner = Arc::new(NameInterner::new());
        let results = intern_batches(&executor, &interner, batches(&vocabulary));
        let ids = mapping_check(&interner, &results, &format!("{threads} threads"));
        assert!(ids.contains_key("") && ids.contains_key(&"x".repeat(LONG_NAME_BYTES)), "{threads} threads");

        let reader = interner.clone();
        let expected: Arc<Vec<(String, u32)>> = Arc::new(ids.into_iter().collect());
        let readers = (0..BATCH_COUNT).map(|reader| (reader, expected.clone())).collect();
        let read = map(
            &executor,
            readers,
            Arc::new(move |(first, names): (usize, Arc<Vec<(String, u32)>>)| {
                names.iter().cycle().skip(first).take(names.len()).all(|(name, id)| reader.name(NameId(*id)) == name)
            }),
        );
        assert_eq!(read, vec![Ok::<bool, PanicRecord>(true); BATCH_COUNT], "{threads} threads read every name back");
    }
}

#[test]
fn intern_racing_threads_agree_on_every_id_at_8_threads() {
    let vocabulary = vocabulary();
    let executor = ThreadExecutor::new(8);
    let interner = Arc::new(NameInterner::new());
    let rotations = (0..RACE_JOB_COUNT)
        .map(|job| vocabulary.iter().cycle().skip(job % 4).take(vocabulary.len()).cloned().collect())
        .collect();
    let results = intern_batches(&executor, &interner, rotations);
    let ids = mapping_check(&interner, &results, "8 racing threads");
    assert_eq!(ids.len(), VOCABULARY_SIZE);
}

#[test]
fn intern_records_calls_names_and_bytes_as_counters() {
    let vocabulary = vocabulary();
    let session = session_counting(Level::Info, None);
    let executor = ThreadExecutor::new(2);
    let interner = Arc::new(NameInterner::new());
    let results = intern_batches(&executor, &interner, batches(&vocabulary));
    let trace = session.end();
    let ids = mapping_check(&interner, &results, "counters");
    let statistics = interner.statistics();
    assert!(statistics.cache_bytes > 0, "the workers' caches serve the interner");
    drop(executor);
    assert_eq!(interner.statistics().cache_bytes, 0, "the workers' caches gave their bytes back as they ended");
    let totals = intern_counter_totals(&trace);
    let calls = totals.get("intern.cache_hits").copied().unwrap_or(0) + totals["intern.cache_misses"];
    assert_eq!(calls, DRAW_COUNT as u64);
    assert_eq!(totals["intern.names"], ids.len() as u64);
    assert_eq!(totals["intern.bytes"], ids.keys().map(|name| name.len() as u64).sum::<u64>());
    assert_eq!(totals["intern.bytes"], statistics.name_bytes);
}

/// The sum of each interning counter in `trace`, a counter never recorded left out.
fn intern_counter_totals(trace: &Trace) -> BTreeMap<&'static str, u64> {
    let mut totals: BTreeMap<&'static str, u64> = BTreeMap::new();
    for event in trace.events.iter().filter(|event| event.kind == EventKind::Counter) {
        let name = trace.name(event);
        if name.starts_with("intern.") {
            *totals.entry(name).or_default() += event.arguments[0];
        }
    }
    totals
}

/// The totals interning `names` in order into a fresh interner records: one hit per name seen before, one miss and its
/// bytes per name first seen.
fn intern_counter_expected(names: &[&str]) -> BTreeMap<&'static str, u64> {
    let mut seen: Vec<&str> = Vec::new();
    let mut expected = BTreeMap::new();
    for &name in names {
        if seen.contains(&name) {
            *expected.entry("intern.cache_hits").or_default() += 1;
        } else {
            seen.push(name);
            *expected.entry("intern.cache_misses").or_default() += 1;
            *expected.entry("intern.names").or_default() += 1;
            *expected.entry("intern.bytes").or_default() += name.len() as u64;
        }
    }
    expected
}

const JOB_NAMES: [&str; 5] = ["first", "second", "first", "third", "second"];

#[test]
fn intern_counters_of_an_interner_made_inside_a_job_reach_its_session() {
    let executors: Vec<(String, Box<dyn Executor>)> = vec![
        ("1 thread".into(), Box::new(ThreadExecutor::new(1))),
        ("2 threads".into(), Box::new(ThreadExecutor::new(2))),
        ("simulated".into(), Box::new(SimulatedExecutor::new(Seed(7)))),
    ];
    for (context, executor) in executors {
        let session = session_counting(Level::Info, None);
        executor.run(Box::new(|_| {
            let interner = NameInterner::new();
            for name in JOB_NAMES {
                interner.intern(name);
            }
        }));
        let trace = session.end();
        assert_eq!(intern_counter_totals(&trace), intern_counter_expected(&JOB_NAMES), "{context}");
    }
}

#[test]
fn intern_counters_reach_only_the_session_they_were_made_in() {
    let outside = NameInterner::new();
    for name in ["made", "outside", "made"] {
        outside.intern(name);
    }

    let first = session_counting(Level::Info, None);
    let interner = NameInterner::new();
    interner.intern("outer");
    let nested = session_counting(Level::Info, None);
    for name in ["inner", "inner", "nested"] {
        interner.intern(name);
    }
    let nested_trace = nested.end();
    interner.intern("outer");
    let first_trace = first.end();
    assert_eq!(intern_counter_totals(&nested_trace), intern_counter_expected(&["inner", "inner", "nested"]));
    assert_eq!(intern_counter_totals(&first_trace), intern_counter_expected(&["outer", "outer"]));

    outside.intern("after");
    let second = session_counting(Level::Info, None);
    SimulatedExecutor::new(Seed(11)).run(Box::new(|_| {
        let interner = NameInterner::new();
        for name in JOB_NAMES {
            interner.intern(name);
        }
    }));
    let second_trace = second.end();
    assert_eq!(intern_counter_totals(&second_trace), intern_counter_expected(&JOB_NAMES));
}

#[test]
fn name_get_of_an_id_not_returned_is_none() {
    let interner = NameInterner::new();
    let id = interner.intern("only");
    assert_eq!(interner.name_get(id), Some("only"));
    assert_eq!(interner.name_get(NameId(1)), None);
    assert_eq!(interner.name_get(NameId(u32::MAX)), None);
}

#[test]
#[should_panic(expected = "NameId 7 was never returned by this interner")]
fn name_of_an_id_not_returned_panics() {
    NameInterner::new().name(NameId(7));
}

/// The interner on one thread against a model: the input's bytes split at `0` and `,` are names, each read lossily as
/// UTF-8; on one thread a name's id is the count of distinct names before its first appearance, every name reads back,
/// and no id past them reads anything.
fn intern_model_check(bytes: &[u8]) {
    let interner = NameInterner::new();
    let mut first_seen: Vec<String> = Vec::new();
    for piece in bytes.split(|&byte| byte == 0 || byte == b',') {
        let name = String::from_utf8_lossy(piece);
        let expected = match first_seen.iter().position(|seen| *seen == name) {
            Some(index) => index,
            None => {
                first_seen.push(name.clone().into_owned());
                first_seen.len() - 1
            }
        };
        let id = interner.intern(&name);
        assert_eq!(id.index(), expected, "`{}`", name.escape_debug());
        assert_eq!(interner.name(id), name);
    }
    assert_eq!(interner.name_count(), first_seen.len() as u64);
    assert_eq!(interner.name_get(NameId(first_seen.len() as u32)), None);
}

#[test]
fn intern_matches_the_first_seen_model() {
    const ALPHABET: &[u8] = b"ab,\0\xc3\xbc\xff";
    let test = SeededTest { target: "harness", name: "intern_matches_the_first_seen_model", seeds_full: 200 };
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(512) as usize;
        let bytes: Vec<u8> = (0..length).map(|_| ALPHABET[random.below(ALPHABET.len() as u64) as usize]).collect();
        intern_model_check(&bytes);
        Ok(())
    });
}

/// A key as types have them: some name other types by id, so a pool holds chains and trees of keys.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Key {
    Leaf(u32),
    Pair(TypeId, TypeId),
    Triple([TypeId; 3]),
}

/// Interns `count` seeded keys over earlier ones, as every job does alike, giving each step's id.
fn keys_intern(pool: &TypePool<Key>, seed: Seed, count: usize) -> Vec<TypeId> {
    let mut random = Random::from_seed(seed);
    let mut ids: Vec<TypeId> = Vec::with_capacity(count);
    for _ in 0..count {
        let earlier = |random: &mut Random| ids[random.below(ids.len() as u64) as usize];
        let key = match random.below(3) {
            0 if !ids.is_empty() => Key::Pair(earlier(&mut random), earlier(&mut random)),
            1 if !ids.is_empty() => Key::Triple(std::array::from_fn(|_| earlier(&mut random))),
            _ => Key::Leaf(random.below(64) as u32),
        };
        ids.push(pool.intern(key));
    }
    ids
}

/// Every id reads back a key that interns to it, and equal keys have one id.
fn pool_check(pool: &TypePool<Key>, ids: &[TypeId], context: &str) {
    let mut distinct: Vec<u32> = ids.iter().map(|id| id.0).collect();
    distinct.sort_unstable();
    distinct.dedup();
    for &id in &distinct {
        assert_eq!(pool.intern(*pool.key(TypeId(id))), TypeId(id), "{context}: id {id}");
    }
    assert_eq!(pool.type_count(), distinct.len() as u64, "{context}: each key is linked once");
}

#[test]
fn type_pool_racing_threads_agree_on_every_id() {
    for threads in [1, 2, 8] {
        let executor = ThreadExecutor::new(threads);
        let pool = Arc::new(TypePool::new([]));
        let shared = pool.clone();
        let work = Arc::new(move |_: usize| keys_intern(&shared, CORPUS_SEED, VOCABULARY_SIZE));
        let results = map(&executor, (0..RACE_JOB_COUNT).collect(), work);
        let results: Vec<Vec<TypeId>> = results.into_iter().map(|ids| ids.expect("no job panics")).collect();
        for ids in &results {
            assert_eq!(ids, &results[0], "{threads} threads give one key two ids");
        }
        pool_check(&pool, &results[0], &format!("{threads} threads"));
    }
}

#[test]
fn type_pool_seeds_take_the_first_ids_and_count_with_the_rest() {
    let session = session_counting(Level::Info, None);
    let pool = TypePool::new((0..20).map(Key::Leaf));
    for index in 0..20 {
        assert_eq!(pool.intern(Key::Leaf(index)), TypeId(index));
        assert_eq!(pool.key(TypeId(index)), &Key::Leaf(index));
    }
    assert_eq!(pool.intern(Key::Pair(TypeId(1), TypeId(2))), TypeId(20));
    let totals = intern_counter_totals(&session.end());
    assert_eq!(totals["intern.types"], 21);
    assert!(totals["intern.type_bytes"] < pool.bytes(), "the bytes count the roots beside the chunks");
}

/// The recorded counts of `intern.types` in `trace`, one per event.
fn type_counts_recorded(trace: &Trace) -> Vec<u64> {
    let counters = trace.events.iter().filter(|event| event.kind == EventKind::Counter);
    let types = counters.filter(|event| trace.name(event) == "intern.types");
    types.map(|event| event.arguments[0]).collect()
}

/// Racing workers count each linked type once between them, and a job records its count as one event, however many types
/// it linked.
#[test]
fn type_pool_workers_record_their_types_once_per_job() {
    for threads in [2, 8] {
        let session = session_counting(Level::Info, None);
        let executor = ThreadExecutor::new(threads);
        let pool = Arc::new(TypePool::new([]));
        let shared = pool.clone();
        let work = Arc::new(move |job: usize| {
            keys_intern(&shared, Seed(job as u64 / 2), VOCABULARY_SIZE);
        });
        for result in map(&executor, (0..RACE_JOB_COUNT).collect(), work) {
            result.expect("no job panics");
        }
        let counts = type_counts_recorded(&session.end());
        assert_eq!(counts.iter().sum::<u64>(), pool.type_count(), "{threads} threads count each type once");
        assert!(pool.type_count() > RACE_JOB_COUNT as u64, "the jobs link more types than the bound allows events");
        assert!(counts.len() <= RACE_JOB_COUNT, "{threads} threads record {} events", counts.len());
    }
}

#[test]
fn type_counts_reach_only_the_session_they_were_made_in() {
    let pool = TypePool::new((0..3).map(Key::Leaf));
    let outer = session_counting(Level::Info, None);
    pool.intern(Key::Leaf(3));
    let nested = session_counting(Level::Info, None);
    for leaf in 0..6 {
        pool.intern(Key::Leaf(leaf));
    }
    let nested_trace = nested.end();
    for leaf in 0..10 {
        pool.intern(Key::Leaf(leaf));
    }
    let outer_trace = outer.end();
    assert_eq!(type_counts_recorded(&nested_trace), [2], "the nested session's types alone");
    assert_eq!(type_counts_recorded(&outer_trace), [1, 4], "the outer session's types before and after the nested one");

    pool.intern(Key::Leaf(10));
    let later = session_counting(Level::Info, None);
    pool.intern(Key::Leaf(0));
    assert!(type_counts_recorded(&later.end()).is_empty(), "a type made outside every session is in none");
    assert_eq!(pool.type_count(), 11);
}

#[test]
#[should_panic(expected = "TypeId 7 was never returned by this pool")]
fn type_pool_key_of_an_id_not_returned_panics() {
    TypePool::<Key>::new([]).key(TypeId(7));
}

#[test]
fn type_pool_matches_the_first_seen_model() {
    let test = SeededTest { target: "harness", name: "type_pool_matches_the_first_seen_model", seeds_full: 200 };
    seeded_run(&test, |seed| {
        let pool = TypePool::new([]);
        let ids = keys_intern(&pool, seed, 300);
        let mut next = 0;
        for id in &ids {
            if id.0 > next {
                return Err(format!("{id:?} follows {next} distinct keys"));
            }
            next = next.max(id.0 + 1);
        }
        pool_check(&pool, &ids, "one thread");
        Ok(())
    });
}
