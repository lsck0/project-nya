//! Spans, log events and counters as 32-byte events in per-thread rings, COMPILER_SPEC, Tracing.
//!
//! A traced run goes through these steps:
//!
//! 1. `session_begin` makes the calling thread record into a new session.
//! 2. `spawner_session_capture` and `spawner_session_install` make a job record into its spawner's session.
//! 3. `probe!` opens a span through `span_begin`, which is also where a fault is injected; `log_record` and
//!    `counter_record` record log events and counters.
//! 4. `ThreadRing::event_record` keeps each event in the ring of the thread that recorded it.
//! 5. `Session::end` stops the recording, and `Trace::from_rings` collects every thread's events.
//! 6. `Trace::chrome_json` writes them in Chrome's trace format, under the build and the seed they come from.
//!
//! A crash report reads a session that still runs, through a `SessionReader`; a seeded test that fails reads the last
//! sessions its case began through `sessions_watch`.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::marker::PhantomData;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, TryLockError, Weak};
use std::thread::ThreadId;

use crate::jobs::{lock, lock_for_a_moment, tried_for_a_moment};
use crate::log::Level;
use crate::meter::{Owner, owner_enter};
use crate::reserve;
use crate::sim::{Clock, Seed};

/// The events a thread's ring keeps before it overwrites its oldest, 32 MiB of events.
pub const RING_CAPACITY: usize = 1 << 20;
/// The text bytes a thread's ring keeps before it overwrites its oldest.
pub const TEXT_CAPACITY: usize = 1 << 20;
/// The open spans a thread's ring has room for before their list grows, past the 10 000 deep chains of queries a worker's
/// stack holds.
const OPEN_SPAN_CAPACITY: usize = 1 << 14;
/// The names whose lost additions a ring has room for before their list grows, many times those of all call sites.
const LOST_COUNTER_CAPACITY: usize = 1 << 14;
/// The events the crash funnel writes, the last ones of all threads' rings together.
pub const CRASH_EVENT_COUNT: usize = 4096;
/// The bytes of their texts it writes, the last ones, so that the whole report fits its reserve.
const CRASH_TEXT_BYTES: usize = 1 << 20;
/// The threads one session records: `Event::thread` is a `u8`, and a further thread's events are dropped.
pub const SESSION_THREAD_LIMIT: usize = 256;

/// A static name: a probe, log message or counter, registered once per call site.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TraceName(pub u32);

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventKind {
    SpanBegin,
    SpanEnd,
    Log,
    Counter,
}

impl EventKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::SpanBegin => "span_begin",
            Self::SpanEnd => "span_end",
            Self::Log => "log",
            Self::Counter => "counter",
        }
    }
}

/// A span's argument, a log event's two arguments, or a counter's value in `arguments[0]`; a log text is
/// `arguments[1]`'s offset into the session's text ring when `has_text` is set.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Event {
    pub timestamp_ns: u64,
    pub arguments: [u64; 2],
    pub name: TraceName,
    pub kind: EventKind,
    pub level: u8,
    pub has_text: bool,
    pub thread: u8,
}

const _: () = assert!(size_of::<Event>() == 32);

// ------------------------------------------------------------------------------------------------------------ names

static NAMES: RwLock<Vec<&'static str>> = RwLock::new(Vec::new());

/// The name's id; a name registered twice keeps its first id.
pub fn name_register(name: &'static str) -> TraceName {
    let mut names = NAMES.write().unwrap_or_else(PoisonError::into_inner);
    let index = match names.iter().position(|known| *known == name) {
        Some(index) => index,
        None => {
            names.push(name);
            names.len() - 1
        }
    };
    TraceName(index as u32)
}

/// Every registered name, none where a stopped thread holds their lock.
fn names_snapshot(patience: LockPatience) -> Vec<&'static str> {
    let read = match patience {
        LockPatience::Endless => Some(NAMES.read().unwrap_or_else(PoisonError::into_inner)),
        LockPatience::Moment => tried_for_a_moment(|| match NAMES.try_read() {
            Ok(names) => Some(names),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }),
    };
    read.map(|names| names.clone()).unwrap_or_default()
}

fn name_text(name: TraceName) -> &'static str {
    NAMES.read().unwrap_or_else(PoisonError::into_inner).get(name.0 as usize).copied().unwrap_or_default()
}

// --------------------------------------------------------------------------------------------------------- sessions

/// Where a session injects its fault: a `Panic` at each probe of the name, which `-compiler_fault` gives, or once a
/// `Refusal` of memory to the work at each probe that one of the numbers comes before.
#[derive(Clone)]
pub enum FaultProbe {
    Panic(String),
    Refusal(Arc<[AtomicU64]>),
}

/// The bytes of an injected refusal.
const FAULT_REFUSED_BYTES: usize = 4_242;

impl FaultProbe {
    fn is_at(&self, name: TraceName) -> bool {
        match self {
            Self::Panic(probe) => probe == name_text(name),
            Self::Refusal(before) => before.iter().filter(|left| left.fetch_sub(1, Ordering::Relaxed) == 0).count() > 0,
        }
    }
}

pub struct SessionOptions {
    pub clock: Arc<dyn Clock>,
    pub fault_probe: Option<FaultProbe>,
    pub log_level: Level,
}

/// The events recorded on the calling thread, and on every thread running a job spawned under it, until `end`.
pub struct Session {
    previous: PreviousSession,
    shared: Arc<SessionShared>,
    thread_bound: PhantomData<*const ()>,
}

/// What every thread recording into one session shares.
struct SessionShared {
    clock: Arc<dyn Clock>,
    fault_probe: Option<FaultProbe>,
    log_level: Level,
    rings: Mutex<Vec<RegisteredRing>>,
    threads_without_ring: Mutex<Vec<ThreadId>>,
    /// The xxh3 of each file's bytes at its last read, for the crash report.
    inputs: Mutex<BTreeMap<PathBuf, u64>>,
}

pub fn session_begin(options: SessionOptions) -> Session {
    let shared = Arc::new(SessionShared {
        clock: options.clock,
        fault_probe: options.fault_probe,
        log_level: options.log_level,
        // Room for every thread at once, so that a push never calls the allocator under the lock.
        rings: Mutex::new(Vec::with_capacity(SESSION_THREAD_LIMIT)),
        threads_without_ring: Mutex::new(Vec::with_capacity(SESSION_THREAD_LIMIT)),
        inputs: Mutex::new(BTreeMap::new()),
    });
    session_watched_add(&shared);
    let previous = thread_session_replace(Some(ThreadSession::new(&shared)));
    Session { previous, shared, thread_bound: PhantomData }
}

impl Session {
    pub fn end(self) -> Trace {
        drop(self.previous);
        Trace::from_rings(&self.shared, None, LockPatience::Endless)
    }
}

/// The most sessions `SessionsWatched` holds, enough for a case that compares runs, few enough for their rings.
const SESSIONS_WATCHED_MAX: usize = 4;

/// The last sessions that began on a thread while it was watched, ended or not, oldest first.
#[derive(Default)]
pub(crate) struct SessionsWatched(VecDeque<Arc<SessionShared>>);

thread_local! {
    /// What `sessions_watch` collects on the calling thread; `None` while it does not run.
    static WATCHED: RefCell<Option<SessionsWatched>> = const { RefCell::new(None) };
}

/// Runs `work`, which does not unwind, and gives the last sessions it began on the calling thread beside its output.
pub(crate) fn sessions_watch<Output, Work>(work: Work) -> (Output, SessionsWatched)
where
    Work: FnOnce() -> Output,
{
    let outer = WATCHED.with(|watched| watched.replace(Some(SessionsWatched::default())));
    let output = work();
    let sessions = WATCHED.with(|watched| watched.replace(outer));
    (output, sessions.unwrap_or_default())
}

fn session_watched_add(shared: &Arc<SessionShared>) {
    WATCHED.with_borrow_mut(|watched| {
        let Some(SessionsWatched(sessions)) = watched else { return };
        if sessions.len() == SESSIONS_WATCHED_MAX {
            sessions.pop_front();
        }
        sessions.push_back(Arc::clone(shared));
    });
}

impl SessionsWatched {
    /// Each session's last `event_limit` events.
    pub(crate) fn traces(&self, event_limit: usize) -> Vec<Trace> {
        let limit = TraceLimit { events: event_limit, text_bytes: usize::MAX };
        self.0.iter().map(|session| Trace::from_rings(session, Some(limit), LockPatience::Endless)).collect()
    }
}

/// The session a thread records into, and its ring there once it recorded an event.
struct ThreadSession {
    session: Arc<SessionShared>,
    ring: Option<SharedRing>,
    ring_is_missing: bool,
}

thread_local! {
    /// The calling thread's session; `None` outside every session.
    static CURRENT: RefCell<Option<ThreadSession>> = const { RefCell::new(None) };
}

impl ThreadSession {
    fn new(session: &Arc<SessionShared>) -> Self {
        Self { session: Arc::clone(session), ring: None, ring_is_missing: false }
    }

    /// The thread's ring, looked up at its first event; `None` past `SESSION_THREAD_LIMIT` threads and where the
    /// machine refuses its memory: the thread then records nothing and its work goes on.
    fn ring_or_register(&mut self) -> Option<&SharedRing> {
        if self.ring.is_none() && !self.ring_is_missing {
            self.ring = thread_ring_find_or_register(&self.session);
            self.ring_is_missing = self.ring.is_none();
        }
        self.ring.as_ref()
    }

    /// Records the event in the thread's ring and gives the ring, still locked. Inlined, so each caller writes its
    /// constant kind and arguments straight into the ring.
    #[inline(always)]
    fn event_record(&mut self, record: &EventRecord<'_>) -> Option<LockedRing<'_>> {
        self.ring_or_register()?;
        let shared = self.ring.as_ref()?;
        let timestamp_ns = self.session.clock.now_ns();
        let mut contents = lock(shared);
        contents.event_record(timestamp_ns, record);
        Some(LockedRing { shared, contents })
    }
}

struct LockedRing<'ring> {
    shared: &'ring SharedRing,
    contents: MutexGuard<'ring, ThreadRing>,
}

/// Makes the calling thread record into `next` until the returned guard drops.
fn thread_session_replace(next: Option<ThreadSession>) -> PreviousSession {
    // The interner batches its counts per thread: they belong to the session they were made in.
    crate::intern::thread_counts_record();
    PreviousSession { session: CURRENT.with(|current| current.replace(next)) }
}

/// Makes the thread record into its previous session again when dropped.
pub(crate) struct PreviousSession {
    session: Option<ThreadSession>,
}

impl Drop for PreviousSession {
    fn drop(&mut self) {
        crate::intern::thread_counts_record();
        CURRENT.with(|current| current.replace(self.session.take()));
    }
}

/// Runs `work` on the calling thread's session; `None` outside one or while it is borrowed.
fn thread_session_with<Output>(work: impl FnOnce(&mut ThreadSession) -> Option<Output>) -> Option<Output> {
    CURRENT.try_with(|current| work(current.try_borrow_mut().ok()?.as_mut()?)).ok().flatten()
}

/// What the threads of the calling thread's session share; `None` outside one or while it is borrowed.
fn thread_session_shared() -> Option<Arc<SessionShared>> {
    CURRENT
        .try_with(|current| current.try_borrow().ok()?.as_ref().map(|thread| Arc::clone(&thread.session)))
        .ok()
        .flatten()
}

/// Whether the calling thread records into a session: the compiler is running, and a simulated read is a fault point.
pub fn session_is_active() -> bool {
    thread_session_shared().is_some()
}

/// The session of the thread that spawns a job, carried to the thread that runs it, `jobs::JobContext`.
#[derive(Clone)]
pub(crate) struct SpawnerSession {
    session: Option<Arc<SessionShared>>,
}

pub(crate) fn spawner_session_capture() -> SpawnerSession {
    SpawnerSession { session: thread_session_shared() }
}

/// Makes the calling thread record into the spawner's session, or into none for a job spawned outside every session,
/// until the guard drops; no guard when it records there already.
pub(crate) fn spawner_session_install(spawner: &SpawnerSession) -> Option<PreviousSession> {
    let recording = CURRENT.with(|current| current.borrow().as_ref().map(|thread| Arc::as_ptr(&thread.session)));
    if recording == spawner.session.as_ref().map(Arc::as_ptr) {
        return None;
    }
    Some(thread_session_replace(spawner.session.as_ref().map(ThreadSession::new)))
}

// -------------------------------------------------------------------------------------------------------- recording

/// What to record of one event; the ring adds the time and the thread.
struct EventRecord<'text> {
    kind: EventKind,
    level: Level,
    name: TraceName,
    arguments: [u64; 2],
    text: Option<&'text str>,
}

/// Closes its span when dropped.
pub struct SpanGuard {
    name: TraceName,
    /// `None` when the span recorded nothing.
    open: Option<OpenSpan>,
}

struct OpenSpan {
    /// The thread's open spans below this one.
    depth: usize,
    ring: SharedRing,
}

/// Opens a span and injects the session's fault there, inside the span, so its unwinding closes it; `probe!` registers
/// the name once per call site. Where the thread's work was refused memory it unwinds instead,
/// `crash::memory_refusal_raise`.
pub fn span_begin(name: TraceName, argument: u64) -> SpanGuard {
    if reserve::is_refused() {
        crate::crash::memory_refusal_raise();
    }
    let mut fault = None;
    let open = thread_session_with(|thread| {
        let open = span_open(thread, name, argument)?;
        fault = thread.session.fault_probe.as_ref().filter(|fault| fault.is_at(name)).cloned();
        Some(open)
    });
    let span = SpanGuard { name, open };
    match fault {
        Some(FaultProbe::Panic(probe)) => panic!("fault injected at probe {probe}"),
        Some(FaultProbe::Refusal(_)) => crate::crash::read_refusal_raise(FAULT_REFUSED_BYTES),
        None => {}
    }
    span
}

/// Records the span's begin and adds it to the thread's open spans.
fn span_open(thread: &mut ThreadSession, name: TraceName, argument: u64) -> Option<OpenSpan> {
    let begin =
        EventRecord { kind: EventKind::SpanBegin, level: Level::Trace, name, arguments: [argument, 0], text: None };
    let mut ring = thread.event_record(&begin)?;
    let depth = ring.contents.open_spans.len();
    ring.contents.open_spans.push(name);
    Some(OpenSpan { depth, ring: Arc::clone(ring.shared) })
}

impl Drop for SpanGuard {
    fn drop(&mut self) {
        let Some(open) = self.open.take() else {
            return;
        };
        let end = EventRecord {
            kind: EventKind::SpanEnd,
            level: Level::Trace,
            name: self.name,
            arguments: [0, 0],
            text: None,
        };
        let closed = thread_session_with(|thread| {
            let mut ring = thread.event_record(&end)?;
            if !Arc::ptr_eq(ring.shared, &open.ring) {
                return None;
            }
            ring.contents.open_spans.truncate(open.depth);
            Some(())
        });
        // The thread records into another session than the span's, into none, or its session is borrowed.
        if closed.is_none() {
            lock(&open.ring).open_spans.truncate(open.depth);
        }
    }
}

/// `let _span = probe!("lex");` or `probe!("lex", bytes)`: opens a span until the guard drops.
#[macro_export]
macro_rules! probe {
    ($name:literal) => {
        $crate::probe!($name, 0)
    };
    ($name:literal, $argument:expr) => {{
        static NAME: ::std::sync::OnceLock<$crate::trace::TraceName> = ::std::sync::OnceLock::new();
        $crate::trace::span_begin(*NAME.get_or_init(|| $crate::trace::name_register($name)), $argument)
    }};
}

/// Whether the calling thread's session takes `level`, so that a caller makes a log event's text only then.
pub fn level_is_recorded(level: Level) -> bool {
    thread_session_with(|thread| Some(level <= thread.session.log_level)).unwrap_or(false)
}

/// A log event, recorded when the calling thread's session takes its level.
pub(crate) fn log_record(level: Level, name: TraceName, arguments: [u64; 2], text: Option<&str>) {
    thread_session_with(|thread| {
        if level > thread.session.log_level {
            return None;
        }
        thread.event_record(&EventRecord { kind: EventKind::Log, level, name, arguments, text }).map(drop)
    });
}

/// A counter's addition, recorded at every level as spans are.
pub(crate) fn counter_record(name: TraceName, value: u64) {
    let addition =
        EventRecord { kind: EventKind::Counter, level: Level::Trace, name, arguments: [value, 0], text: None };
    thread_session_with(|thread| thread.event_record(&addition).map(drop));
}

// ------------------------------------------------------------------------------------------------------------ rings

type SharedRing = Arc<Mutex<ThreadRing>>;

/// A thread's ring beside its id, so registering a thread searches the ids without locking a ring.
struct RegisteredRing {
    thread_id: ThreadId,
    ring: SharedRing,
}

impl SessionShared {
    /// The calling thread's ring, registered at its first event; `None` past `SESSION_THREAD_LIMIT` threads and where
    /// the machine refuses the ring's memory. The ring is made while no lock is held: a thread that stops in the
    /// allocator would keep it, and a crash report reads the list.
    fn ring_register(&self) -> Option<SharedRing> {
        let _owner = owner_enter(Owner::Harness);
        let thread_id = std::thread::current().id();
        let rings = lock(&self.rings);
        if let Some(registered) = rings.iter().find(|registered| registered.thread_id == thread_id) {
            return Some(Arc::clone(&registered.ring));
        }
        let has_place = rings.len() < SESSION_THREAD_LIMIT;
        drop(rings);
        if lock(&self.threads_without_ring).contains(&thread_id) {
            return None;
        }
        let ring = has_place.then(|| reserve::without(|| ThreadRing::new(RING_CAPACITY, TEXT_CAPACITY))).flatten();
        let registered = ring.and_then(|ring| self.ring_add(thread_id, ring));
        if registered.is_none() {
            self.thread_missing_add(thread_id);
        }
        registered
    }

    /// Gives the ring its thread's number; `None` where other threads took the last places meanwhile.
    fn ring_add(&self, thread_id: ThreadId, ring: ThreadRing) -> Option<SharedRing> {
        let ring = Arc::new(Mutex::new(ring));
        let mut rings = lock(&self.rings);
        lock(&ring).thread = u8::try_from(rings.len()).ok()?;
        rings.push(RegisteredRing { thread_id, ring: Arc::clone(&ring) });
        Some(ring)
    }

    /// Keeps a thread that has no ring, so that its next job in the session does not ask for one again. The list never
    /// grows under its lock: past its room, as many threads as a session records, no further one is counted.
    fn thread_missing_add(&self, thread_id: ThreadId) {
        let mut threads = lock(&self.threads_without_ring);
        if threads.len() < threads.capacity() {
            threads.push(thread_id);
        }
    }

    /// Every registered thread's ring, in order of first event; the list is free again when this returns.
    fn rings_registered(&self, patience: LockPatience) -> Vec<SharedRing> {
        let Some(rings) = patience.lock(&self.rings) else { return Vec::new() };
        rings.iter().map(|registered| Arc::clone(&registered.ring)).collect()
    }
}

/// The calling thread's ring in `session`, taken from the thread's last ring when that was this session's, so a worker
/// running many jobs of one session registers once.
fn thread_ring_find_or_register(session: &Arc<SessionShared>) -> Option<SharedRing> {
    if let Some(ring) = last_ring_in_session(session) {
        return Some(ring);
    }
    let ring = session.ring_register()?;
    last_ring_store(session, &ring);
    Some(ring)
}

/// The session and ring a thread last registered in, weak so an ended session frees its rings; the weak session keeps
/// its address from being reused while `last_ring_in_session` compares against it.
struct LastRing {
    session: Weak<SessionShared>,
    ring: Weak<Mutex<ThreadRing>>,
}

thread_local! {
    static LAST_RING: RefCell<Option<LastRing>> = const { RefCell::new(None) };
}

fn last_ring_in_session(session: &Arc<SessionShared>) -> Option<SharedRing> {
    LAST_RING
        .try_with(|last| {
            let last = last.try_borrow().ok()?;
            let last = last.as_ref()?;
            if !std::ptr::eq(last.session.as_ptr(), Arc::as_ptr(session)) {
                return None;
            }
            last.ring.upgrade()
        })
        .ok()
        .flatten()
}

fn last_ring_store(session: &Arc<SessionShared>, ring: &SharedRing) {
    let _ = LAST_RING.try_with(|last| {
        if let Ok(mut last) = last.try_borrow_mut() {
            *last = Some(LastRing { session: Arc::downgrade(session), ring: Arc::downgrade(ring) });
        }
    });
}

/// Where the oldest entry of a ring lies that keeps `kept` of its `written` entries.
fn ring_start(kept: usize, capacity: usize, written: u64) -> usize {
    if kept < capacity { 0 } else { (written % capacity as u64) as usize }
}

/// One thread's events and texts in one session, each a ring overwriting its oldest, and its open spans. A counter's
/// additions outlast their events: `counters_lost` holds the sum of those overwritten, by `TraceName`, and is empty
/// until the ring is full.
struct ThreadRing {
    thread: u8,
    event_capacity: usize,
    events: Vec<Event>,
    events_written: u64,
    counters_lost: Vec<u64>,
    text_capacity: usize,
    text: Vec<u8>,
    text_written: u64,
    /// The names of the open spans, innermost last.
    open_spans: Vec<TraceName>,
}

impl ThreadRing {
    /// An empty ring of thread 0 with all its memory reserved, so that recording never allocates, or `None` where the
    /// machine refuses it. The system gives a page of it at the first event written there.
    fn new(event_capacity: usize, text_capacity: usize) -> Option<Self> {
        let mut ring = Self {
            thread: 0,
            event_capacity,
            events: Vec::new(),
            events_written: 0,
            counters_lost: Vec::new(),
            text_capacity,
            text: Vec::new(),
            text_written: 0,
            open_spans: Vec::new(),
        };
        ring.events.try_reserve_exact(event_capacity).ok()?;
        ring.counters_lost.try_reserve_exact(LOST_COUNTER_CAPACITY).ok()?;
        ring.text.try_reserve_exact(text_capacity).ok()?;
        ring.open_spans.try_reserve_exact(OPEN_SPAN_CAPACITY).ok()?;
        Some(ring)
    }

    /// Keeps the record as an event of this thread, its text in the text ring. Inlined into its one caller.
    #[inline(always)]
    fn event_record(&mut self, timestamp_ns: u64, record: &EventRecord<'_>) {
        let mut arguments = record.arguments;
        if let Some(text) = record.text {
            let (offset, length) = self.text_push(text);
            arguments = [length, offset];
        }
        self.event_push(Event {
            timestamp_ns,
            arguments,
            name: record.name,
            kind: record.kind,
            level: record.level as u8,
            has_text: record.text.is_some(),
            thread: self.thread,
        });
    }

    fn event_push(&mut self, event: Event) {
        if self.events.len() < self.event_capacity {
            self.events.push(event);
        } else {
            let slot = (self.events_written % self.event_capacity as u64) as usize;
            let lost = std::mem::replace(&mut self.events[slot], event);
            if lost.kind == EventKind::Counter {
                self.counter_lost_add(&lost);
            }
        }
        self.events_written += 1;
    }

    fn counter_lost_add(&mut self, lost: &Event) {
        let index = lost.name.0 as usize;
        if self.counters_lost.len() <= index {
            self.counters_lost.resize(index + 1, 0);
        }
        self.counters_lost[index] = self.counters_lost[index].wrapping_add(lost.arguments[0]);
    }

    fn events_lost(&self) -> u64 {
        self.events_written - self.events.len() as u64
    }

    /// Appends the last `count` kept events to `events`, oldest first.
    fn events_copy_last(&self, count: usize, events: &mut Vec<Event>) {
        let start = ring_start(self.events.len(), self.event_capacity, self.events_written);
        let (newer, older) = self.events.split_at(start);
        let skipped = self.events.len().saturating_sub(count);
        let skipped_older = skipped.min(older.len());
        events.extend_from_slice(&older[skipped_older..]);
        events.extend_from_slice(&newer[skipped - skipped_older..]);
    }

    /// Appends the text, cut at a character boundary to the ring's capacity, and returns its offset and length.
    fn text_push(&mut self, text: &str) -> (u64, u64) {
        let bytes = &text.as_bytes()[..text.floor_char_boundary(self.text_capacity)];
        let offset = self.text_written;
        let free = self.text_capacity - self.text.len();
        let (appended, mut rest) = bytes.split_at(bytes.len().min(free));
        self.text.extend_from_slice(appended);
        self.text_written += appended.len() as u64;
        // Twice at most: up to the ring's end, then from its start.
        while !rest.is_empty() {
            let slot = (self.text_written % self.text_capacity as u64) as usize;
            let (copied, after) = rest.split_at(rest.len().min(self.text_capacity - slot));
            self.text[slot..slot + copied.len()].copy_from_slice(copied);
            self.text_written += copied.len() as u64;
            rest = after;
        }
        (offset, bytes.len() as u64)
    }

    /// The kept text bytes with an offset in `wanted`, oldest first, with the offset of the first.
    fn text_ordered(&self, wanted: &Range<u64>) -> TextRing {
        let oldest = self.text_written - self.text.len() as u64;
        let begin = wanted.start.clamp(oldest, self.text_written);
        let end = wanted.end.clamp(begin, self.text_written);
        let start = ring_start(self.text.len(), self.text_capacity, self.text_written);
        let (newer, older) = self.text.split_at(start);
        let skipped = (begin - oldest) as usize;
        let taken = (end - oldest) as usize;
        let mut bytes = Vec::with_capacity(taken - skipped);
        bytes.extend_from_slice(&older[skipped.min(older.len())..taken.min(older.len())]);
        bytes.extend_from_slice(&newer[skipped.saturating_sub(older.len())..taken.saturating_sub(older.len())]);
        TextRing { offset: begin, bytes }
    }
}

// ------------------------------------------------------------------------------------------------------------ trace

/// One thread's kept text bytes; `offset` is the ring offset of `bytes[0]`.
#[derive(Default)]
struct TextRing {
    offset: u64,
    bytes: Vec<u8>,
}

/// One thread's open spans, innermost last.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ThreadStack {
    pub thread: u8,
    pub probes: Vec<&'static str>,
}

/// `ThreadStack` before its names are looked up.
struct OpenSpans {
    thread: u8,
    names: Vec<TraceName>,
}

/// A session's events in recording order per thread, threads in order of first event.
pub struct Trace {
    pub events: Vec<Event>,
    names: Vec<&'static str>,
    texts: Vec<TextRing>,
    threads_without_ring: usize,
    pub events_lost: u64,
    counters_lost: Vec<u64>,
}

/// What the rings of a session overwrote.
#[derive(Default)]
struct EventsLost {
    count: u64,
    counters: Vec<u64>,
}

impl EventsLost {
    fn sum(rings: &[SharedRing], patience: LockPatience) -> Self {
        let mut lost = Self::default();
        for ring in rings {
            let Some(ring) = patience.lock(ring) else { continue };
            lost.count += ring.events_lost();
            if lost.counters.len() < ring.counters_lost.len() {
                lost.counters.resize(ring.counters_lost.len(), 0);
            }
            for (total, added) in lost.counters.iter_mut().zip(&ring.counters_lost) {
                *total = total.wrapping_add(*added);
            }
        }
        lost
    }
}

/// The events of `rings`, thread by thread, or the last `limit` of all, merged by time. After each ring only the last
/// `limit` stay, so a report never holds more than twice as many.
fn events_collect(rings: &[SharedRing], limit: Option<usize>, patience: LockPatience) -> Vec<Event> {
    let limit_per_ring = limit.unwrap_or(usize::MAX);
    let kept_in = |ring: &SharedRing| patience.lock(ring).map_or(0, |ring| ring.events.len().min(limit_per_ring));
    let kept: usize = rings.iter().map(kept_in).sum();
    let mut events: Vec<Event> = Vec::with_capacity(kept.min(limit_per_ring.saturating_mul(2)));
    for ring in rings {
        let Some(ring) = patience.lock(ring) else { continue };
        ring.events_copy_last(limit_per_ring, &mut events);
        drop(ring);
        if let Some(limit) = limit {
            events.sort_by_key(|event| (event.timestamp_ns, event.thread));
            events.drain(..events.len().saturating_sub(limit));
        }
    }
    events
}

/// Where the texts of `events`, which are in order of time, lie in each thread's ring: the newest that make `bytes_max`
/// together.
fn text_ranges_select(events: &[Event], thread_count: usize, bytes_max: usize) -> Vec<Range<u64>> {
    let mut ranges = vec![0..0; thread_count];
    let mut bytes_left = bytes_max as u64;
    for event in events.iter().rev().filter(|event| event.has_text) {
        let [length, offset] = event.arguments;
        let Some(left) = bytes_left.checked_sub(length) else { break };
        bytes_left = left;
        let Some(range) = ranges.get_mut(usize::from(event.thread)) else { continue };
        range.start = offset;
        range.end = range.end.max(offset + length);
    }
    ranges
}

/// The most that a reader takes of a session's events, over all threads, and of their texts, the last ones of both.
#[derive(Clone, Copy)]
struct TraceLimit {
    events: usize,
    text_bytes: usize,
}

impl Trace {
    /// Every thread's events and texts, or the last of them that `limit` allows, merged by time. A thread whose ring
    /// stays locked past `patience` has none. What the rings overwrote is told where no limit leaves events out.
    fn from_rings(shared: &SessionShared, limit: Option<TraceLimit>, patience: LockPatience) -> Self {
        let rings = shared.rings_registered(patience);
        let events = events_collect(&rings, limit.map(|limit| limit.events), patience);
        let ranges = match limit {
            Some(limit) => text_ranges_select(&events, rings.len(), limit.text_bytes),
            None => vec![0..u64::MAX; rings.len()],
        };
        let text_read = |(ring, wanted): (&SharedRing, &Range<u64>)| match patience.lock(ring) {
            Some(ring) => ring.text_ordered(wanted),
            None => TextRing::default(),
        };
        let texts = rings.iter().zip(&ranges).map(text_read).collect();
        let threads_without_ring = patience.lock(&shared.threads_without_ring).map_or(0, |threads| threads.len());
        let lost = if limit.is_none() { EventsLost::sum(&rings, patience) } else { EventsLost::default() };
        Self {
            events,
            names: names_snapshot(patience),
            texts,
            threads_without_ring,
            events_lost: lost.count,
            counters_lost: lost.counters,
        }
    }

    pub fn name(&self, event: &Event) -> &'static str {
        self.names.get(event.name.0 as usize).copied().unwrap_or_default()
    }

    /// The text of a log event, `None` without one or once its ring overwrote it.
    pub fn text(&self, event: &Event) -> Option<&str> {
        if !event.has_text {
            return None;
        }
        let [length, offset] = event.arguments;
        let ring = self.texts.get(usize::from(event.thread))?;
        let start = usize::try_from(offset.checked_sub(ring.offset)?).ok()?;
        let end = start.checked_add(usize::try_from(length).ok()?)?;
        std::str::from_utf8(ring.bytes.get(start..end)?).ok()
    }

    /// The trace alone in the Chrome trace format, as `traces_chrome_json` writes several.
    pub fn chrome_json(&self, build_line: &str, seed: Seed) -> String {
        traces_chrome_json(std::slice::from_ref(self), build_line, seed)
    }

    /// The trace's last `count` log events, oldest first, each as its level, its name and its text or arguments.
    pub fn log_lines(&self, count: usize) -> Vec<String> {
        let logs: Vec<&Event> = self.events.iter().filter(|event| event.kind == EventKind::Log).collect();
        logs[logs.len().saturating_sub(count)..].iter().map(|event| self.log_line(event)).collect()
    }

    fn log_line(&self, event: &Event) -> String {
        let level = Level::from_index(event.level).map_or("unknown", Level::name);
        let name = self.name(event);
        match self.text(event) {
            Some(text) => format!("{level} {name}: {text}"),
            None => format!("{level} {name}: {} {}", event.arguments[0], event.arguments[1]),
        }
    }

    /// One event in the Chrome trace format, of the process `process`; `counter_total` is a counter's total once the
    /// event was added.
    fn chrome_event(&self, event: &Event, process: usize, counter_total: u64) -> serde_json::Value {
        let mut value = serde_json::json!({
            "name": self.name(event),
            "ts": event.timestamp_ns as f64 / 1000.0,
            "pid": process,
            "tid": event.thread,
        });
        match event.kind {
            EventKind::SpanBegin => {
                value["ph"] = "B".into();
                value["args"] = serde_json::json!({ "argument": event.arguments[0] });
            }
            EventKind::SpanEnd => value["ph"] = "E".into(),
            EventKind::Log => {
                value["ph"] = "i".into();
                value["s"] = "t".into();
                value["args"] = self.log_fields(event).into();
            }
            EventKind::Counter => {
                value["ph"] = "C".into();
                value["args"] = serde_json::json!({ "value": counter_total });
            }
        }
        value
    }

    /// The `C` events that begin the trace of the process `process`, one for each counter that lost additions with
    /// their sum, at the time of the oldest event that is left.
    fn chrome_counters_lost(&self, process: usize) -> impl Iterator<Item = serde_json::Value> {
        let start_ns = self.events.iter().map(|event| event.timestamp_ns).min().unwrap_or(0);
        let lost = self.counters_lost.iter().zip(&self.names).filter(|(total, _)| **total > 0);
        lost.map(move |(total, name)| {
            let args = serde_json::json!({ "value": total });
            let ts = start_ns as f64 / 1000.0;
            serde_json::json!({ "name": name, "ts": ts, "pid": process, "tid": 0, "ph": "C", "args": args })
        })
    }

    /// Beside each event, a counter's total once it was added, over every thread's additions by time, those of one time
    /// by thread and then in ring order, which the stable sort keeps; 0 beside any other event. A total begins with the
    /// additions that were lost.
    fn counter_totals(&self) -> Vec<u64> {
        let mut order: Vec<usize> =
            (0..self.events.len()).filter(|&index| self.events[index].kind == EventKind::Counter).collect();
        order.sort_by_key(|&index| (self.events[index].timestamp_ns, self.events[index].thread));
        let mut running: BTreeMap<u32, u64> = BTreeMap::new();
        let mut totals = vec![0; self.events.len()];
        for index in order {
            let event = &self.events[index];
            let lost = self.counters_lost.get(event.name.0 as usize).copied().unwrap_or(0);
            let total = running.entry(event.name.0).or_insert(lost);
            *total = total.wrapping_add(event.arguments[0]);
            totals[index] = *total;
        }
        totals
    }

    /// A log event's level and its text, null once its ring overwrote it, or its arguments when it has no text.
    fn log_fields(&self, event: &Event) -> serde_json::Map<String, serde_json::Value> {
        let level = Level::from_index(event.level).map_or("unknown", Level::name);
        let mut fields = serde_json::Map::new();
        fields.insert("level".to_owned(), level.into());
        if event.has_text {
            fields.insert("text".to_owned(), self.text(event).into());
        } else {
            fields.insert("arguments".to_owned(), serde_json::json!(event.arguments));
        }
        fields
    }

    /// One event decoded for the crash report: its kind, name, thread, time, level, arguments and text.
    pub(crate) fn event_json(&self, event: &Event) -> serde_json::Value {
        let mut value = serde_json::json!({
            "kind": event.kind.name(),
            "name": self.name(event),
            "thread": event.thread,
            "timestamp_ns": event.timestamp_ns,
        });
        match event.kind {
            EventKind::Log => {
                for (key, field) in self.log_fields(event) {
                    value[key] = field;
                }
            }
            EventKind::SpanBegin | EventKind::Counter => value["argument"] = event.arguments[0].into(),
            EventKind::SpanEnd => {}
        }
        value
    }
}

/// The Chrome trace format, which Perfetto loads: spans as `B` and `E`, log events as thread instants, counters as `C`
/// events of their running total in time order, `ts` in microseconds. Each trace is a process, numbered from 1, and
/// `otherData` names the build and the seed all of them come from, how many threads had no ring to record in, and how
/// many events the full rings lost, whose counters begin with what was lost.
pub fn traces_chrome_json(traces: &[Trace], build_line: &str, seed: Seed) -> String {
    let mut events: Vec<serde_json::Value> = Vec::with_capacity(traces.iter().map(|trace| trace.events.len()).sum());
    for (index, trace) in traces.iter().enumerate() {
        events.extend(trace.chrome_counters_lost(index + 1));
        let totals = trace.counter_totals();
        events
            .extend(trace.events.iter().zip(totals).map(|(event, total)| trace.chrome_event(event, index + 1, total)));
    }
    let mut run = serde_json::json!({ "build": build_line, "seed": seed.0 });
    let threads_without_ring: usize = traces.iter().map(|trace| trace.threads_without_ring).sum();
    if threads_without_ring > 0 {
        run["threads_not_recorded"] = threads_without_ring.into();
    }
    let events_lost: u64 = traces.iter().map(|trace| trace.events_lost).sum();
    if events_lost > 0 {
        run["events_lost"] = events_lost.into();
    }
    serde_json::json!({ "traceEvents": events, "displayTimeUnit": "ns", "otherData": run }).to_string()
}

/// The total a trace in the Chrome format of `Trace::chrome_json` holds for `counter`, the largest value of its `C`
/// events; `None` when the trace never added to it.
pub fn chrome_counter_total(chrome: &serde_json::Value, counter: &str) -> Option<u64> {
    chrome["traceEvents"]
        .as_array()?
        .iter()
        .filter(|event| event["ph"] == "C" && event["name"] == counter)
        .filter_map(|event| event["args"]["value"].as_u64())
        .max()
}

// ----------------------------------------------------------------------------------------------------- crash report

/// How long a reader of a running session waits for a lock: until it has it where every thread runs, or for a moment,
/// `lock_for_a_moment`, where a signal stopped one, which may hold it for good.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LockPatience {
    Endless,
    Moment,
}

impl LockPatience {
    fn lock<Value>(self, mutex: &Mutex<Value>) -> Option<MutexGuard<'_, Value>> {
        match self {
            Self::Endless => Some(lock(mutex)),
            Self::Moment => lock_for_a_moment(mutex),
        }
    }
}

/// What a crash report reads of a session that still runs; nothing outside one.
pub(crate) struct SessionReader {
    session: Option<Arc<SessionShared>>,
    patience: LockPatience,
}

impl SessionReader {
    /// The calling thread's session.
    pub(crate) fn of_thread() -> Self {
        Self { session: thread_session_shared(), patience: LockPatience::Endless }
    }

    /// The session a thread worked in that a signal stopped.
    pub(crate) fn of_stopped(spawner: &SpawnerSession) -> Self {
        Self { session: spawner.session.clone(), patience: LockPatience::Moment }
    }

    /// Outside every session.
    pub(crate) fn of_none() -> Self {
        Self { session: None, patience: LockPatience::Moment }
    }

    /// The session's last `CRASH_EVENT_COUNT` events.
    pub(crate) fn trace(&self) -> Option<Trace> {
        let session = self.session.as_deref()?;
        let limit = TraceLimit { events: CRASH_EVENT_COUNT, text_bytes: CRASH_TEXT_BYTES };
        Some(Trace::from_rings(session, Some(limit), self.patience))
    }

    /// Every thread's open spans. The panic hook calls this, and it waits for each lock it takes: a thread holds the
    /// ring list, a ring or the names only for a few copies that cannot panic outside an event's recording, and a panic
    /// inside that finds no session here, the thread's being borrowed, so the hook never waits for its own thread. It
    /// holds one lock at a time, so threads that panic together wait for each other and none loses a stack.
    pub(crate) fn open_spans(&self) -> Vec<ThreadStack> {
        let Some(session) = &self.session else { return Vec::new() };
        let rings = session.rings_registered(self.patience);
        let spans: Vec<OpenSpans> = rings.iter().filter_map(|ring| self.open_spans_copy(ring)).collect();
        // Copied last, so it holds the name of every span; none is known where the lock is held for good.
        let names = names_snapshot(self.patience);
        let name_find = |name: &TraceName| names.get(name.0 as usize).copied().unwrap_or("unknown");
        let stack = |spans: &OpenSpans| ThreadStack {
            thread: spans.thread,
            probes: spans.names.iter().map(name_find).collect(),
        };
        spans.iter().map(stack).collect()
    }

    fn open_spans_copy(&self, ring: &SharedRing) -> Option<OpenSpans> {
        let ring = self.patience.lock(ring)?;
        Some(OpenSpans { thread: ring.thread, names: ring.open_spans.clone() })
    }

    /// Gives `read` each file the session read, in path order, with the xxh3 of its bytes. The files are not copied,
    /// since their number has no bound.
    pub(crate) fn inputs_read<Output, Read>(&self, read: Read) -> Output
    where
        Read: FnOnce(&mut dyn Iterator<Item = (&PathBuf, &u64)>) -> Output,
    {
        let inputs = self.session.as_ref().and_then(|session| self.patience.lock(&session.inputs));
        read(&mut inputs.iter().flat_map(|inputs| inputs.iter()))
    }
}

/// Keeps the hash of a file the calling thread's session read, for the crash report; outside a session, nothing. The
/// lock is taken for the insert alone, so jobs that read side by side hash side by side.
pub(crate) fn input_hash_record(path: &Path, bytes: &[u8]) {
    if let Some(session) = thread_session_shared() {
        let _owner = owner_enter(Owner::Harness);
        let hash = xxhash_rust::xxh3::xxh3_64(bytes);
        let path = path.to_path_buf();
        lock(&session.inputs).insert(path, hash);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::deep_stack_run;

    fn ring_of(event_capacity: usize, text_capacity: usize) -> ThreadRing {
        ThreadRing::new(event_capacity, text_capacity).expect("the machine gives a small ring")
    }

    fn event_at(timestamp_ns: u64) -> Event {
        Event {
            timestamp_ns,
            arguments: [0, 0],
            name: TraceName(0),
            kind: EventKind::Log,
            level: 0,
            has_text: false,
            thread: 0,
        }
    }

    #[test]
    fn ring_overwrites_oldest_events_in_order() {
        let mut ring = ring_of(4, 8);
        for timestamp in 0..6 {
            ring.event_push(event_at(timestamp));
        }
        let last = |count: usize| {
            let mut events = Vec::new();
            ring.events_copy_last(count, &mut events);
            events.iter().map(|event| event.timestamp_ns).collect::<Vec<u64>>()
        };
        assert_eq!(last(usize::MAX), [2, 3, 4, 5]);
        assert_eq!(last(4), [2, 3, 4, 5]);
        assert_eq!(last(3), [3, 4, 5]);
        assert_eq!(last(1), [5]);
        assert_eq!(last(0), [0; 0]);
    }

    /// The events of a second thread would grow a list that holds the first one's alone.
    #[test]
    fn trace_takes_room_for_every_ring_at_once() {
        let session =
            session_begin(SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace });
        let name = name_register("trace.unit.room");
        (0..100).for_each(|value| counter_record(name, value));
        let second = Arc::new(Mutex::new(ThreadRing { thread: 1, ..ring_of(4, 4) }));
        lock(&second).event_push(event_at(1));
        let thread_id = lock(&session.shared.rings)[0].thread_id;
        lock(&session.shared.rings).push(RegisteredRing { thread_id, ring: second });
        let trace = session.end();
        assert_eq!((trace.events.len(), trace.events.capacity()), (101, 101));
    }

    /// A crash report has 24 MiB for the events of up to 256 threads: it holds little more than the events and texts it
    /// takes, the last ones over all threads.
    #[test]
    fn a_crash_report_copies_the_events_and_texts_it_takes_alone() {
        const RINGS: u8 = 16;
        const TEXT: &str = "a text of a thread";
        let session =
            session_begin(SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace });
        let thread_id = std::thread::current().id();
        for thread in 0..RINGS {
            let mut ring = ThreadRing { thread, ..ring_of(CRASH_EVENT_COUNT, TEXT_CAPACITY) };
            for index in 0..CRASH_EVENT_COUNT as u64 {
                let text = format!("{TEXT} {thread} {index}");
                let record = EventRecord {
                    kind: EventKind::Log,
                    level: Level::Info,
                    name: TraceName(0),
                    arguments: [0, 0],
                    text: Some(&text),
                };
                ring.event_record(index * u64::from(thread + 1), &record);
            }
            lock(&session.shared.rings).push(RegisteredRing { thread_id, ring: Arc::new(Mutex::new(ring)) });
        }
        let trace = SessionReader::of_thread().trace().expect("the session runs");
        let all = Trace::from_rings(&session.shared, None, LockPatience::Endless);
        let mut last: Vec<(u64, u8, Option<&str>)> =
            all.events.iter().map(|event| (event.timestamp_ns, event.thread, all.text(event))).collect();
        last.sort_by_key(|(timestamp_ns, thread, _)| (*timestamp_ns, *thread));
        let taken: Vec<(u64, u8, Option<&str>)> =
            trace.events.iter().map(|event| (event.timestamp_ns, event.thread, trace.text(event))).collect();
        assert_eq!(taken, last[last.len() - CRASH_EVENT_COUNT..]);
        assert!(trace.events.capacity() <= 2 * CRASH_EVENT_COUNT, "{} events", trace.events.capacity());
        let copied: usize = trace.texts.iter().map(|text| text.bytes.len()).sum();
        let wanted: usize = taken.iter().filter_map(|(_, _, text)| *text).map(str::len).sum();
        assert_eq!(copied, wanted);
        drop(session.end());
    }

    /// A thread without a ring is one thread, however many jobs it runs in the session, and asks for its ring once.
    #[test]
    fn a_thread_without_a_ring_counts_once() {
        let session =
            session_begin(SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace });
        let thread_id = deep_stack_run(|| std::thread::current().id());
        for _ in 0..SESSION_THREAD_LIMIT {
            let ring = Arc::new(Mutex::new(ring_of(1, 1)));
            lock(&session.shared.rings).push(RegisteredRing { thread_id, ring });
        }
        let name = name_register("trace.unit.no_ring");
        let spawner = spawner_session_capture();
        for _ in 0..2 {
            deep_stack_run(|| {
                for _ in 0..3 {
                    let _installed = spawner_session_install(&spawner);
                    counter_record(name, 1);
                }
            });
        }
        let trace: serde_json::Value =
            serde_json::from_str(&session.end().chrome_json("", Seed(0))).expect("the trace is JSON");
        assert_eq!(trace["otherData"]["threads_not_recorded"], 2);
    }

    /// A ring that grew while it recorded would make the allocator calls of a run depend on its events.
    #[test]
    fn ring_never_grows_while_it_records() {
        let mut ring = ring_of(1000, 1000);
        let places = |ring: &ThreadRing| {
            (ring.events.as_ptr(), ring.text.as_ptr(), ring.open_spans.as_ptr(), ring.counters_lost.as_ptr())
        };
        let reserved = places(&ring);
        for name in 0..2000 {
            let timestamp = u64::from(name);
            ring.event_push(Event { kind: EventKind::Counter, name: TraceName(name), ..event_at(timestamp) });
            ring.text_push("text");
        }
        for _ in 0..10_000 {
            ring.open_spans.push(TraceName(0));
        }
        assert_eq!(places(&ring), reserved);
        assert_eq!((ring.events.len(), ring.text.len()), (1000, 1000));
    }

    /// A thread that fills its ring keeps the totals of its counters, one whose every event is gone included, and the
    /// trace says how many events are lost.
    #[test]
    fn a_full_ring_keeps_the_totals_and_counts_the_events_it_lost() {
        let session =
            session_begin(SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace });
        let thread_id = std::thread::current().id();
        let ring = Arc::new(Mutex::new(ring_of(4, 4)));
        lock(&session.shared.rings).push(RegisteredRing { thread_id, ring });
        let [early, late] = ["trace.unit.lost_early", "trace.unit.lost_late"].map(name_register);
        counter_record(early, 5);
        (0..9).for_each(|_| counter_record(late, 2));
        let trace: serde_json::Value =
            serde_json::from_str(&session.end().chrome_json("", Seed(0))).expect("the trace is JSON");
        assert_eq!(chrome_counter_total(&trace, "trace.unit.lost_early"), Some(5));
        assert_eq!(chrome_counter_total(&trace, "trace.unit.lost_late"), Some(18));
        assert_eq!(trace["otherData"]["events_lost"], 6);
    }

    #[test]
    fn ring_text_keeps_newest_bytes_with_their_offsets() {
        let mut ring = ring_of(4, 8);
        assert_eq!(ring.text_push("abcdef"), (0, 6));
        assert_eq!(ring.text_push("ghij"), (6, 4));
        let text = ring.text_ordered(&(0..u64::MAX));
        assert_eq!(text.offset, 2);
        assert_eq!(text.bytes, b"cdefghij");
        for (wanted, offset, bytes) in
            [(4..7, 4, "efg"), (7..9, 7, "hi"), (9..99, 9, "j"), (0..3, 2, "c"), (0..0, 2, "")]
        {
            let text = ring.text_ordered(&wanted);
            assert_eq!((text.offset, text.bytes.as_slice()), (offset, bytes.as_bytes()), "{wanted:?}");
        }
    }

    /// Texts of every length up to the capacity, so that each place where a ring fills, ends and starts again is met.
    #[test]
    fn ring_text_is_the_newest_bytes_of_all_texts() {
        let capacity = 7;
        let mut ring = ring_of(4, capacity);
        let mut written: Vec<u8> = Vec::new();
        for index in 0..200_usize {
            let length = index * 5 % (capacity + 1);
            let text: String =
                (0..length).map(|place| char::from(b"abcdefghijklmnopqrstuvwxyz"[(index + place) % 26])).collect();
            assert_eq!(ring.text_push(&text), (written.len() as u64, length as u64));
            written.extend_from_slice(text.as_bytes());
            let kept = &written[written.len().saturating_sub(capacity)..];
            let text = ring.text_ordered(&(0..u64::MAX));
            assert_eq!((text.offset, text.bytes.as_slice()), ((written.len() - kept.len()) as u64, kept));
        }
    }

    #[test]
    fn ring_text_cuts_at_character_boundary() {
        let mut ring = ring_of(4, 5);
        assert_eq!(ring.text_push("ääää"), (0, 4));
    }

    struct ZeroClock;

    impl Clock for ZeroClock {
        fn now_ns(&self) -> u64 {
            0
        }
    }

    #[test]
    fn a_level_is_recorded_where_a_log_event_of_it_is() {
        assert!(!level_is_recorded(Level::Error), "no session records");
        let name = name_register("trace.unit.level");
        let levels = [Level::Error, Level::Warn, Level::Info, Level::Debug, Level::Trace];
        for log_level in levels {
            let session = session_begin(SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level });
            let asked = levels.map(level_is_recorded);
            levels.iter().for_each(|&level| log_record(level, name, [0, 0], None));
            let trace = session.end();
            let recorded = levels.map(|level| trace.events.iter().any(|event| u64::from(event.level) == level as u64));
            assert_eq!(asked, recorded, "a session at {}", log_level.name());
        }
    }

    #[test]
    fn thread_reentering_session_reuses_its_ring() {
        let session =
            session_begin(SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace });
        let name = name_register("trace.unit.reenter");
        counter_record(name, 1);
        let first = last_ring_in_session(&session.shared).map(|ring| Arc::as_ptr(&ring));
        CURRENT.with(|current| {
            if let Some(slot) = current.borrow_mut().as_mut() {
                slot.ring = None;
            }
        });
        counter_record(name, 2);
        assert_eq!(lock(&session.shared.rings).len(), 1);
        assert_eq!(last_ring_in_session(&session.shared).map(|ring| Arc::as_ptr(&ring)), first);
        assert!(first.is_some());
        assert_eq!(session.end().events.len(), 2);
    }

    #[test]
    fn span_closed_in_another_session_leaves_its_own_ring() {
        let options = || SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace };
        let name = name_register("trace.unit.closed_elsewhere");
        let outer = session_begin(options());
        let outermost = span_begin(name, 0);
        let span = span_begin(name, 0);
        let ring = last_ring_in_session(&outer.shared).expect("the spans registered a ring");
        let inner = session_begin(options());
        let inside = span_begin(name, 0);
        drop(span);
        assert_eq!(lock(&ring).open_spans.len(), 1, "the outer span stays open");
        assert_eq!(SessionReader::of_thread().open_spans()[0].probes.len(), 1, "the other session's span stays open");
        drop(inside);
        assert_eq!(SessionReader::of_thread().open_spans()[0].probes.len(), 0);
        assert_eq!(inner.end().events.len(), 3, "both ends are recorded where they happened");
        drop(outermost);
        assert_eq!(lock(&ring).open_spans.len(), 0);
        assert_eq!(outer.end().events.len(), 3);
    }

    /// A crash report reads what a stopped thread's locks leave free, and waits for none of them for good.
    #[test]
    fn a_stopped_session_is_read_past_the_locks_its_threads_keep() {
        let options = || SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace };
        let session = session_begin(options());
        let span = span_begin(name_register("trace.unit.stopped"), 0);
        let reader = SessionReader::of_stopped(&spawner_session_capture());
        assert_eq!(reader.trace().map(|trace| trace.events.len()), Some(1));
        assert_eq!(reader.open_spans().len(), 1);
        let ring = last_ring_in_session(&session.shared).expect("the span registered a ring");
        let kept_ring = lock(&ring);
        assert_eq!(reader.trace().map(|trace| (trace.events.len(), trace.texts.len())), Some((0, 1)));
        assert_eq!(reader.open_spans().len(), 0);
        let kept_rings = lock(&session.shared.rings);
        let kept_inputs = lock(&session.shared.inputs);
        assert_eq!(reader.trace().map(|trace| trace.texts.len()), Some(0));
        assert_eq!(reader.inputs_read(|inputs| inputs.count()), 0);
        drop((kept_ring, kept_rings, kept_inputs));
        drop(span);
        assert_eq!(session.end().events.len(), 2);
    }

    #[test]
    fn last_ring_of_other_session_is_none() {
        let options = || SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace };
        let first = session_begin(options());
        counter_record(name_register("trace.unit.other"), 1);
        drop(first.end());
        let second = session_begin(options());
        assert!(last_ring_in_session(&second.shared).is_none());
        drop(second.end());
    }

    #[test]
    fn name_register_returns_first_id_for_same_name() {
        let first = name_register("trace.unit.same");
        assert_eq!(name_register("trace.unit.same"), first);
        assert_eq!(name_text(first), "trace.unit.same");
    }
}
