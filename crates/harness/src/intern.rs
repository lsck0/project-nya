//! The name interner and the type pool of COMPILER_SPEC, Interned ids and arenas: equal names get one `NameId(u32)`
//! and equal type keys one `TypeId(u32)`, in the order they first come.
//!
//! A name goes through these steps:
//!
//! 1. `NameInterner::intern` hashes the name and looks in the calling thread's cache, `ThreadCache::find`.
//! 2. On a miss `shard_find_or_insert` locks the one shard the hash picks and looks in its table.
//! 3. A new name takes the next id, `id_allocate`, and `name_store` copies its bytes into the id's slot.
//! 4. `ThreadCache::insert` keeps the entry for the thread's next lookup.
//! 5. `NameInterner::name` reads the name back from its id without a lock.
//!
//! `TypePool::intern` follows links from node to node until it finds the key's node or links one of its own, and
//! `TypePool::key` reads a key back. `thread_counts_record` hands the thread's counts to its trace session.
//!
//! Names and type nodes lie in append-only chunks of doubling size, each allocated once and never moved, so a reader
//! never waits on a writer.

use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use hashbrown::HashTable;
use rustc_hash::FxHasher;
use xxhash_rust::xxh3::xxh3_64;

use crate::jobs::{CacheAligned, lock};
use crate::log::Level;
use crate::meter::{Owner, owner_enter};

/// A name's id, dense from 0 in the order its interner first saw each name. It has no `Ord`: ids differ between runs
/// whose threads interleave differently, so nothing is ordered by one, COMPILER_SPEC, Interned ids and arenas.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NameId(pub u32);

impl NameId {
    /// The id as an index into a side table of names.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A type's id in the pool that returned it, equal exactly when the canonical keys are. It has no `Ord`, as `NameId`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TypeId(pub u32);

const SHARD_COUNT: usize = 64;
/// The names a shard has room for from its first one on, near what each holds of the prelude's names.
const SHARD_NAMES_FIRST: usize = 28;
/// The hash bits picking a shard sit above those `hashbrown` takes for a bucket and below the 7 of its control byte.
const SHARD_SHIFT: u32 = 32;
const FIRST_CHUNK_BITS: u32 = 10;
const FIRST_CHUNK_SLOTS: usize = 1 << FIRST_CHUNK_BITS;
/// Chunk 0 holds ids 0 to 1023 and chunk `k > 0` the `1024 << (k - 1)` ids from `1024 << (k - 1)`, so 23 chunks span
/// every `u32`.
const CHUNK_COUNT: usize = (u32::BITS - FIRST_CHUNK_BITS + 1) as usize;
/// The ids a `u32` holds, every one of which the chunks can take.
const NAME_COUNT_MAX: u64 = 1 << u32::BITS;

/// A name's bytes, set once by the thread inserting it.
type Slot = OnceLock<Box<str>>;

/// What a shard gave for a name: its entry, and the name's bytes when this call inserted it, for the thread's counts.
struct ShardEntry {
    entry: Entry,
    inserted_bytes: Option<u64>,
}

/// A name's hash and id, a shard's table entry and a thread cache's; the name itself is read from the id's slot.
#[derive(Clone, Copy)]
struct Entry {
    hash: u64,
    id: NameId,
}

struct Shard {
    table: HashTable<Entry>,
    name_bytes: u64,
}

const _: () = assert!(size_of::<NameId>() == 4);
const _: () = assert!(size_of::<Entry>() == 16);
const _: () = assert!(size_of::<Slot>() == 24);
const _: () = assert!(CHUNK_COUNT == 23);
const _: () = assert!(SHARD_COUNT.is_power_of_two());
const _: () = assert!(SHARD_COUNT.ilog2() + SHARD_SHIFT <= 57);

/// The chunk holding the id `index` and the id's slot in it.
fn chunk_locate(index: u32) -> (usize, usize) {
    let chunk = (u32::BITS - (index >> FIRST_CHUNK_BITS).leading_zeros()) as usize;
    (chunk, index as usize - chunk_start(chunk))
}

/// The first id of `chunk`; past chunk 0 it equals the chunk's slot count.
fn chunk_start(chunk: usize) -> usize {
    if chunk == 0 { 0 } else { FIRST_CHUNK_SLOTS << (chunk - 1) }
}

fn chunk_slots(chunk: usize) -> usize {
    if chunk == 0 { FIRST_CHUNK_SLOTS } else { chunk_start(chunk) }
}

fn chunk_allocate(chunk: usize) -> Box<[Slot]> {
    let slots = chunk_slots(chunk);
    crate::log!(Level::Debug, "intern.chunk", chunk as u64, slots as u64);
    (0..slots).map(|_| OnceLock::new()).collect()
}

fn shard_index(hash: u64) -> usize {
    (hash >> SHARD_SHIFT) as usize & (SHARD_COUNT - 1)
}

/// What a name interner holds, for the memory budget table, R-003.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct InternStatistics {
    /// The distinct names interned.
    pub names: u64,
    /// The names' bytes, each name once, in an allocation of its own.
    pub name_bytes: u64,
    /// The shards' tables: entries and control bytes.
    pub table_bytes: u64,
    /// The chunks allocated so far, every slot counted whether set or not.
    pub chunk_bytes: u64,
    /// The tables of the thread caches serving this interner now, on every thread still running.
    pub cache_bytes: u64,
}

/// Names to `NameId`s and back, shared by every thread of a session. A name's bytes are copied once and live as long as
/// the interner, which is its session's, R-003; dropping it frees them.
pub struct NameInterner {
    /// The bytes of the thread caches serving this interner; its address also tells this interner's caches from
    /// another's.
    cache_bytes: Arc<AtomicU64>,
    /// The ids handed out, and those being handed out by a thread still inside its shard's lock.
    name_count: CacheAligned<AtomicU64>,
    chunks: [OnceLock<Box<[Slot]>>; CHUNK_COUNT],
    /// Each on lines of its own, so two threads locking neighbouring shards never share one.
    shards: [CacheAligned<Mutex<Shard>>; SHARD_COUNT],
}

const _: fn() = || {
    fn shared<Value: Send + Sync>() {}
    shared::<NameInterner>();
};

impl Default for NameInterner {
    fn default() -> Self {
        Self::new()
    }
}

impl NameInterner {
    /// An empty interner.
    pub fn new() -> Self {
        Self {
            cache_bytes: Arc::default(),
            name_count: CacheAligned::new(AtomicU64::new(0)),
            chunks: [const { OnceLock::new() }; CHUNK_COUNT],
            shards: std::array::from_fn(|_| {
                CacheAligned::new(Mutex::new(Shard { table: HashTable::new(), name_bytes: 0 }))
            }),
        }
    }

    /// The id of `name`, the same for every call with an equal name on any thread. Panics once 2^32 distinct names
    /// took every id.
    pub fn intern(&self, name: &str) -> NameId {
        let hash = xxh3_64(name.as_bytes());
        if let Some(id) = thread_cache_with(|cache| cache.find(self, hash, name)).flatten() {
            return id;
        }
        let _owner = owner_enter(Owner::Harness);
        let interned = self.shard_find_or_insert(hash, name);
        thread_cache_with(|cache| cache.insert(&self.cache_bytes, &interned));
        interned.entry.id
    }

    /// The shard's entry for `name`, inserting it with the next id when the shard has none.
    fn shard_find_or_insert(&self, hash: u64, name: &str) -> ShardEntry {
        let mut shard = lock(&self.shards[shard_index(hash)]);
        if let Some(entry) = shard.table.find(hash, |entry| self.entry_holds_name(entry, hash, name)) {
            return ShardEntry { entry: *entry, inserted_bytes: None };
        }
        let id = self.id_allocate();
        self.name_store(id, name);
        let entry = Entry { hash, id };
        if shard.table.is_empty() {
            shard.table.reserve(SHARD_NAMES_FIRST, |entry| entry.hash);
        }
        shard.table.insert_unique(hash, entry, |entry| entry.hash);
        let name_bytes = name.len() as u64;
        shard.name_bytes += name_bytes;
        ShardEntry { entry, inserted_bytes: Some(name_bytes) }
    }

    /// Whether `entry` is the one of `name`, whose hash is `hash`; its slot is set before any table holds it.
    fn entry_holds_name(&self, entry: &Entry, hash: u64, name: &str) -> bool {
        entry.hash == hash && self.name_get(entry.id) == Some(name)
    }

    fn id_allocate(&self) -> NameId {
        let index = self.name_count.fetch_add(1, Ordering::Relaxed);
        match u32::try_from(index) {
            Ok(index) => NameId(index),
            Err(_) => panic!("the name interner is full: all {NAME_COUNT_MAX} NameIds are taken"),
        }
    }

    fn name_store(&self, id: NameId, name: &str) {
        let (chunk, slot) = chunk_locate(id.0);
        let slots = self.chunks[chunk].get_or_init(|| chunk_allocate(chunk));
        assert!(slots[slot].set(Box::from(name)).is_ok(), "NameId {} was handed out twice", id.0);
    }

    /// The name of an id this interner returned, without a lock. Panics on an id it never returned.
    pub fn name(&self, id: NameId) -> &str {
        match self.name_get(id) {
            Some(name) => name,
            None => panic!("NameId {} was never returned by this interner", id.0),
        }
    }

    /// The name of `id`, `None` for an id this interner has not returned.
    pub fn name_get(&self, id: NameId) -> Option<&str> {
        let (chunk, slot) = chunk_locate(id.0);
        self.chunks[chunk].get()?.get(slot)?.get().map(|name| &**name)
    }

    /// The distinct names interned, counting those another thread is inserting at this moment, so the count may run
    /// ahead of the slots set: `name_get` checks each slot's own `OnceLock`, and the count orders nothing.
    pub fn name_count(&self) -> u64 {
        self.name_count.load(Ordering::Relaxed).min(NAME_COUNT_MAX)
    }

    /// Every name read back with its id, ordered by spelling, the stable key; for dumps and tests.
    pub fn names_by_spelling(&self) -> Vec<(&str, NameId)> {
        let mut names: Vec<(&str, NameId)> = (0..self.name_count())
            .filter_map(|index| {
                let id = NameId(index as u32);
                self.name_get(id).map(|name| (name, id))
            })
            .collect();
        names.sort_unstable_by_key(|(name, _)| *name);
        names
    }

    /// What this interner holds now, its row of R-003's memory table.
    pub fn statistics(&self) -> InternStatistics {
        let mut statistics = InternStatistics {
            names: self.name_count(),
            name_bytes: 0,
            table_bytes: 0,
            chunk_bytes: 0,
            cache_bytes: self.cache_bytes.load(Ordering::Relaxed),
        };
        for shard in &self.shards {
            let shard = lock(shard);
            statistics.name_bytes += shard.name_bytes;
            statistics.table_bytes += shard.table.allocation_size() as u64;
        }
        for (chunk, slots) in self.chunks.iter().enumerate() {
            if slots.get().is_some() {
                statistics.chunk_bytes += (chunk_slots(chunk) * size_of::<Slot>()) as u64;
            }
        }
        statistics
    }
}

// ---------------------------------------------------------------------------------------------------- thread cache

/// The counts a thread made in its current trace session, or outside every session, and has not yet recorded:
/// `intern.cache_hits`, `intern.cache_misses`, `intern.names`, `intern.bytes`, the names' bytes, which never shrink while
/// the interner lives, so their sum is its peak, and `intern.types`, the keys linked in any `TypePool`.
#[derive(Clone, Copy, Default)]
struct ThreadCounts {
    cache_hits: u64,
    cache_misses: u64,
    names: u64,
    bytes: u64,
    types: u64,
}

/// The names a thread's cache has room for from its first, as many as a table of 256 slots takes before it grows: a worker
/// reads about that many in a small program, and would else make its table anew six times on the way there.
const THREAD_NAMES: usize = 224;

/// A thread's names of one interner, kept across files and jobs, so a name it has seen takes no lock; it is emptied
/// when the thread interns into another interner, which keeps its capacity for that one. Its table's bytes are counted
/// in the memory of the interner it serves.
struct ThreadCache {
    /// The cache bytes of the interner served, `None` before the thread first interns.
    serving: Option<Arc<AtomicU64>>,
    table: HashTable<Entry>,
    counts: ThreadCounts,
}

impl ThreadCache {
    const fn new() -> Self {
        Self {
            serving: None,
            table: HashTable::new(),
            counts: ThreadCounts { cache_hits: 0, cache_misses: 0, names: 0, bytes: 0, types: 0 },
        }
    }

    fn serves(&self, cache_bytes: &Arc<AtomicU64>) -> bool {
        self.serving.as_ref().is_some_and(|serving| Arc::ptr_eq(serving, cache_bytes))
    }

    fn find(&mut self, interner: &NameInterner, hash: u64, name: &str) -> Option<NameId> {
        if !self.serves(&interner.cache_bytes) {
            return None;
        }
        let id = self.table.find(hash, |entry| interner.entry_holds_name(entry, hash, name))?.id;
        self.counts.cache_hits += 1;
        Some(id)
    }

    /// Adds an entry `find` missed, moving the table's bytes to `cache_bytes` when it served another interner.
    fn insert(&mut self, cache_bytes: &Arc<AtomicU64>, interned: &ShardEntry) {
        let entry = interned.entry;
        let bytes_before = self.table.allocation_size() as u64;
        if !self.serves(cache_bytes) {
            self.table.clear();
            if let Some(served) = self.serving.replace(cache_bytes.clone()) {
                served.fetch_sub(bytes_before, Ordering::Relaxed);
            }
            cache_bytes.fetch_add(bytes_before, Ordering::Relaxed);
            self.table.reserve(THREAD_NAMES, |entry| entry.hash);
        }
        self.table.insert_unique(entry.hash, entry, |entry| entry.hash);
        let bytes_after = self.table.allocation_size() as u64;
        if bytes_after != bytes_before {
            cache_bytes.fetch_add(bytes_after - bytes_before, Ordering::Relaxed);
        }
        self.counts.cache_misses += 1;
        if let Some(bytes) = interned.inserted_bytes {
            self.counts.names += 1;
            self.counts.bytes += bytes;
        }
    }
}

impl Drop for ThreadCache {
    fn drop(&mut self) {
        if let Some(served) = &self.serving {
            served.fetch_sub(self.table.allocation_size() as u64, Ordering::Relaxed);
        }
    }
}

thread_local! {
    static CACHE: RefCell<ThreadCache> = const { RefCell::new(ThreadCache::new()) };
}

/// Runs `work` on the calling thread's cache; `None` while the thread is being torn down and its cache is gone.
fn thread_cache_with<Output>(work: impl FnOnce(&mut ThreadCache) -> Output) -> Option<Output> {
    CACHE.try_with(|cache| work(&mut cache.borrow_mut())).ok()
}

/// Records the calling thread's interning counts since its last record into its trace session, each counter only when
/// it moved, and drops them outside a session; the trace calls it before the thread's session changes.
pub(crate) fn thread_counts_record() {
    let Some(counts) = thread_cache_with(|cache| std::mem::take(&mut cache.counts)) else {
        return;
    };
    if counts.cache_hits > 0 {
        crate::counter!("intern.cache_hits", counts.cache_hits);
    }
    if counts.cache_misses > 0 {
        crate::counter!("intern.cache_misses", counts.cache_misses);
    }
    if counts.names > 0 {
        crate::counter!("intern.names", counts.names);
        crate::counter!("intern.bytes", counts.bytes);
    }
    if counts.types > 0 {
        crate::counter!("intern.types", counts.types);
    }
}

// ------------------------------------------------------------------------------------------------------- type pool

const ROOT_BITS: u32 = 12;
const ROOT_COUNT: usize = 1 << ROOT_BITS;
const LEVEL_BITS: u32 = 2;
const CHILD_COUNT: usize = 1 << LEVEL_BITS;

struct HashedKey<Key> {
    hash: u64,
    key: Key,
}

/// A key with its hash, set once by the thread that took the node's id, and the links below it: an id plus one, 0 for
/// none.
struct KeyNode<Key> {
    key: OnceLock<HashedKey<Key>>,
    children: [AtomicU32; CHILD_COUNT],
}

const _: () = assert!(size_of::<KeyNode<()>>() == 32);

/// What a pool counts, written once per new key by the thread that brings it.
struct TypeCounts {
    /// The ids taken, those of nodes that lost their race among them.
    taken: AtomicU64,
    /// The keys linked, each once.
    linked: AtomicU64,
}

/// Canonical type keys to `TypeId`s and back, shared by every thread of a session, no operation taking a lock, since
/// every checking thread interns. The keys lie in a hash trie: a key's hash picks a root, then a child per level, two
/// bits each.
pub struct TypePool<Key> {
    counts: CacheAligned<TypeCounts>,
    chunks: [OnceLock<Box<[KeyNode<Key>]>>; CHUNK_COUNT],
    roots: Box<[AtomicU32]>,
}

const _: fn() = || {
    fn shared<Value: Send + Sync>() {}
    shared::<TypePool<u64>>();
};

impl<Key: Hash + Eq> TypePool<Key> {
    /// A pool holding `seeds`, distinct keys, whose ids are 0, 1, 2 and on in their order, the same in every process.
    pub fn new(seeds: impl IntoIterator<Item = Key>) -> Self {
        const { assert!(!std::mem::needs_drop::<Key>(), "a key owns no memory, so `bytes` counts all the pool holds") }
        let pool = Self {
            counts: CacheAligned::new(TypeCounts { taken: AtomicU64::new(0), linked: AtomicU64::new(0) }),
            chunks: [const { OnceLock::new() }; CHUNK_COUNT],
            roots: (0..ROOT_COUNT).map(|_| AtomicU32::new(0)).collect(),
        };
        for (index, seed) in seeds.into_iter().enumerate() {
            let id = pool.intern(seed);
            assert!(id.0 as usize == index, "the pool's seeds are distinct");
        }
        pool
    }

    /// The id of `key`, the same for every call with an equal key on any thread. An empty link is claimed by
    /// compare-and-swap once the node's key is set; a thread losing the race compares its key with the winner's and
    /// takes its id or goes on below it, its own node left unlinked, its id never returned. Panics once every id is
    /// taken.
    pub fn intern(&self, key: Key) -> TypeId {
        let mut hasher = FxHasher::default();
        key.hash(&mut hasher);
        let hash = hasher.finish();
        let mut link = &self.roots[hash as usize & (ROOT_COUNT - 1)];
        let mut hash_bits_used = ROOT_BITS;
        // The key moves into a node of its own at the first empty link, so one of the two is always set.
        let mut key = Some(key);
        let mut own_id = None;
        loop {
            let mut linked = link.load(Ordering::Acquire);
            if linked == 0 {
                let id = match own_id.or_else(|| key.take().map(|key| self.key_node_create(hash, key))) {
                    Some(id) => id,
                    None => panic!("a key is written to one node"),
                };
                own_id = Some(id);
                match self.key_node_link(link, id) {
                    Ok(()) => return id,
                    Err(winner) => linked = winner,
                }
            }
            let linked_id = TypeId(linked - 1);
            let node = self.key_node(linked_id);
            let sought = || key.as_ref().or_else(|| own_id.map(|id| self.key(id)));
            if node.key.get().is_some_and(|held| held.hash == hash && Some(&held.key) == sought()) {
                return linked_id;
            }
            let child = hash.checked_shr(hash_bits_used).unwrap_or(0) as usize & (CHILD_COUNT - 1);
            link = &node.children[child];
            hash_bits_used += LEVEL_BITS;
        }
    }

    /// Links the node of `id` into the empty `link`; the error is the link of the thread that was faster.
    fn key_node_link(&self, link: &AtomicU32, id: TypeId) -> Result<(), u32> {
        link.compare_exchange(0, id.0 + 1, Ordering::AcqRel, Ordering::Acquire)?;
        self.counts.linked.fetch_add(1, Ordering::Relaxed);
        thread_cache_with(|cache| cache.counts.types += 1);
        Ok(())
    }

    fn key_node(&self, id: TypeId) -> &KeyNode<Key> {
        let (chunk, slot) = chunk_locate(id.0);
        match self.chunks[chunk].get().and_then(|nodes| nodes.get(slot)) {
            Some(node) => node,
            None => panic!("TypeId {} was never returned by this pool", id.0),
        }
    }

    /// Takes the next id and sets its node's key, linked nowhere yet.
    fn key_node_create(&self, hash: u64, key: Key) -> TypeId {
        let index = self.counts.taken.fetch_add(1, Ordering::Relaxed);
        let Some(id) = u32::try_from(index).ok().filter(|index| *index != u32::MAX) else {
            panic!("the type pool is full: every TypeId is taken")
        };
        let (chunk, slot) = chunk_locate(id);
        let nodes = self.chunks[chunk].get_or_init(|| {
            let _owner = owner_enter(Owner::Harness);
            let slots = chunk_slots(chunk);
            crate::log!(Level::Debug, "intern.type_chunk", chunk as u64, slots as u64);
            let bytes = (slots * size_of::<KeyNode<Key>>()) as u64;
            crate::counter!("intern.type_bytes", bytes);
            (0..slots)
                .map(|_| KeyNode { key: OnceLock::new(), children: [const { AtomicU32::new(0) }; CHILD_COUNT] })
                .collect()
        });
        assert!(nodes[slot].key.set(HashedKey { hash, key }).is_ok(), "TypeId {id} was handed out twice");
        TypeId(id)
    }

    /// The key of an id this pool returned, without a lock. Panics on an id it never returned.
    pub fn key(&self, id: TypeId) -> &Key {
        match self.key_node(id).key.get() {
            Some(held) => &held.key,
            None => panic!("TypeId {} was never returned by this pool", id.0),
        }
    }

    /// The distinct keys interned.
    pub fn type_count(&self) -> u64 {
        self.counts.linked.load(Ordering::Relaxed)
    }

    /// One past the highest id taken. Above `type_count` where threads raced for one key, since a loser's id is lost.
    pub fn id_end(&self) -> u64 {
        self.counts.taken.load(Ordering::Relaxed)
    }

    /// The chunks' and roots' bytes, every node counted whether set or not, its row of R-003's memory table: all the
    /// pool holds, since `new` takes no key that owns memory beside its node.
    pub fn bytes(&self) -> u64 {
        let chunks = self.chunks.iter().enumerate().filter(|(_, nodes)| nodes.get().is_some());
        let nodes: usize = chunks.map(|(chunk, _)| chunk_slots(chunk)).sum();
        (nodes * size_of::<KeyNode<Key>>() + ROOT_COUNT * size_of::<AtomicU32>()) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_locate_puts_each_boundary_id_in_its_chunk() {
        assert_eq!(chunk_locate(0), (0, 0));
        assert_eq!(chunk_locate(1023), (0, 1023));
        assert_eq!(chunk_locate(1024), (1, 0));
        assert_eq!(chunk_locate(2047), (1, 1023));
        assert_eq!(chunk_locate(2048), (2, 0));
        assert_eq!(chunk_locate(u32::MAX), (CHUNK_COUNT - 1, (1 << 31) - 1));
    }

    #[test]
    fn chunks_follow_each_other_and_span_every_u32() {
        let mut next = 0u64;
        for chunk in 0..CHUNK_COUNT {
            assert_eq!(chunk_start(chunk) as u64, next, "chunk {chunk}");
            let last = next + chunk_slots(chunk) as u64 - 1;
            assert_eq!(chunk_locate(last as u32), (chunk, chunk_slots(chunk) - 1));
            next += chunk_slots(chunk) as u64;
        }
        assert_eq!(next, NAME_COUNT_MAX);
    }

    #[test]
    fn shard_index_reads_bits_neither_bucket_nor_control_byte_reads() {
        assert_eq!(shard_index(u64::MAX >> 32), 0);
        assert_eq!(shard_index(0xfe00_0000_0000_0000), 0);
        assert_eq!(shard_index(5 << SHARD_SHIFT), 5);
    }

    #[test]
    fn thread_cache_empties_when_another_interner_uses_it() {
        let first = NameInterner::new();
        let second = NameInterner::new();
        let a = first.intern("a");
        let b = second.intern("b");
        assert_eq!(second.intern("a"), NameId(1));
        assert_eq!(first.intern("b"), NameId(1));
        assert_eq!(first.intern("a"), a);
        assert_eq!(second.intern("b"), b);
        assert_eq!(thread_cache_with(|cache| cache.serves(&second.cache_bytes)), Some(true));
    }

    #[test]
    fn thread_cache_of_a_dropped_interner_serves_no_new_one() {
        let first = NameInterner::new();
        first.intern("a");
        first.intern("b");
        drop(first);
        let second = NameInterner::new();
        assert_eq!(second.intern("b"), NameId(0));
        assert_eq!(second.name(NameId(0)), "b");
        assert_eq!(second.name_get(NameId(1)), None);
    }

    #[test]
    fn statistics_follow_the_thread_cache_to_the_interner_it_serves() {
        let first = NameInterner::new();
        let second = NameInterner::new();
        for index in 0..100 {
            first.intern(&format!("name_{index}"));
        }
        let cache_bytes = thread_cache_with(|cache| cache.table.allocation_size() as u64);
        assert!(cache_bytes.is_some_and(|bytes| bytes > 0));
        assert_eq!(Some(first.statistics().cache_bytes), cache_bytes);
        second.intern("other");
        assert_eq!(first.statistics().cache_bytes, 0);
        assert_eq!(
            Some(second.statistics().cache_bytes),
            thread_cache_with(|cache| cache.table.allocation_size() as u64)
        );
    }

    #[test]
    fn statistics_count_names_bytes_and_one_chunk() {
        let interner = NameInterner::new();
        for name in ["alpha", "beta", "alpha", ""] {
            interner.intern(name);
        }
        let statistics = interner.statistics();
        assert_eq!(statistics.names, 3);
        assert_eq!(statistics.name_bytes, 9);
        assert!(statistics.table_bytes > 0);
        assert_eq!(statistics.chunk_bytes, (FIRST_CHUNK_SLOTS * size_of::<Slot>()) as u64);
        assert_eq!(
            statistics.cache_bytes,
            thread_cache_with(|cache| cache.table.allocation_size() as u64).unwrap_or(0)
        );
    }

    /// A key whose hash is one value for every key, so all of them share each level's link.
    #[derive(PartialEq, Eq, Debug)]
    struct Colliding(u32);

    impl Hash for Colliding {
        fn hash<State: Hasher>(&self, state: &mut State) {
            state.write_u32(7);
        }
    }

    #[test]
    fn type_pool_tells_apart_keys_of_one_hash() {
        let pool = TypePool::new((0..100).map(Colliding));
        for index in 0..100 {
            assert_eq!(pool.intern(Colliding(index)), TypeId(index));
            assert_eq!(pool.key(TypeId(index)), &Colliding(index));
        }
        assert_eq!(pool.type_count(), 100);
        assert_eq!(pool.counts.taken.load(Ordering::Relaxed), 100, "a hit takes no id");
    }

    /// The id of a thread that lost the race for its key is lost, so the ids after it end past the count of the keys.
    #[test]
    fn the_ids_of_a_type_pool_end_past_its_keys_after_a_lost_race() {
        let pool = TypePool::new([1_u64]);
        pool.key_node_create(0, 1);
        let next = pool.intern(2);
        assert_eq!((next, pool.type_count(), pool.id_end()), (TypeId(2), 2, 3));
    }

    #[test]
    fn thread_counts_record_takes_the_thread_counts_once() {
        let interner = NameInterner::new();
        thread_counts_record();
        interner.intern("counted");
        interner.intern("counted");
        let counts = thread_cache_with(|cache| cache.counts).map(|counts| (counts.cache_hits, counts.cache_misses));
        assert_eq!(counts, Some((1, 1)));
        thread_counts_record();
        assert_eq!(thread_cache_with(|cache| cache.counts.cache_hits + cache.counts.cache_misses), Some(0));
    }
}
