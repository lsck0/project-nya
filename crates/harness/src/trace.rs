//! Spans, log events and counters as 32-byte events in per-thread rings, COMPILER_SPEC, Tracing. The probe macro
//! opens a span and is the fault injection point; a session collects the events of the threads running its work and
//! writes them in Chrome's trace format.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use std::thread::ThreadId;

use crate::log::Level;
use crate::sim::Clock;

/// The events a thread's ring keeps before it overwrites its oldest, 32 MiB of events.
pub const RING_CAPACITY: usize = 1 << 20;
/// The text bytes a thread's ring keeps before it overwrites its oldest.
pub const TEXT_CAPACITY: usize = 1 << 20;
/// The events the crash funnel writes, the last of every thread's ring.
pub const CRASH_EVENT_COUNT: usize = 4096;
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

fn names_snapshot() -> Vec<&'static str> {
    NAMES.read().unwrap_or_else(PoisonError::into_inner).clone()
}

fn name_text(name: TraceName) -> &'static str {
    NAMES.read().unwrap_or_else(PoisonError::into_inner).get(name.0 as usize).copied().unwrap_or_default()
}

// ------------------------------------------------------------------------------------------------------------ rings

fn lock<Value>(mutex: &Mutex<Value>) -> MutexGuard<'_, Value> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One thread's events and texts in one session, each a ring overwriting its oldest, and its open spans.
struct ThreadRing {
    thread: u8,
    event_capacity: usize,
    events: Vec<Event>,
    events_written: u64,
    text_capacity: usize,
    text: Vec<u8>,
    text_written: u64,
    stack: Vec<TraceName>,
}

impl ThreadRing {
    fn new(thread: u8, event_capacity: usize, text_capacity: usize) -> Self {
        Self {
            thread,
            event_capacity,
            events: Vec::new(),
            events_written: 0,
            text_capacity,
            text: Vec::new(),
            text_written: 0,
            stack: Vec::new(),
        }
    }

    fn event_push(&mut self, event: Event) {
        if self.events.len() < self.event_capacity {
            self.events.push(event);
        } else {
            let slot = (self.events_written % self.event_capacity as u64) as usize;
            self.events[slot] = event;
        }
        self.events_written += 1;
    }

    /// The kept events, oldest first.
    fn events_ordered(&self) -> impl Iterator<Item = &Event> {
        let start = if self.events.len() < self.event_capacity {
            0
        } else {
            (self.events_written % self.event_capacity as u64) as usize
        };
        self.events[start..].iter().chain(&self.events[..start])
    }

    /// Appends the text, cut at a character boundary to the ring's capacity, and returns its offset and length.
    fn text_push(&mut self, text: &str) -> (u64, u64) {
        let bytes = &text.as_bytes()[..text.floor_char_boundary(self.text_capacity)];
        let offset = self.text_written;
        for &byte in bytes {
            if self.text.len() < self.text_capacity {
                self.text.push(byte);
            } else {
                let slot = (self.text_written % self.text_capacity as u64) as usize;
                self.text[slot] = byte;
            }
            self.text_written += 1;
        }
        (offset, bytes.len() as u64)
    }

    /// The kept text bytes, oldest first, with the offset of the first.
    fn text_ordered(&self) -> TextRing {
        let start = if self.text.len() < self.text_capacity {
            0
        } else {
            (self.text_written % self.text_capacity as u64) as usize
        };
        let mut bytes = Vec::with_capacity(self.text.len());
        bytes.extend_from_slice(&self.text[start..]);
        bytes.extend_from_slice(&self.text[..start]);
        TextRing { offset: self.text_written - self.text.len() as u64, bytes }
    }
}

/// What every thread recording into one session shares.
struct SessionShared {
    clock: Arc<dyn Clock>,
    fault_probe: Option<String>,
    log_level: Level,
    /// Each thread's ring beside its id, so registering a thread searches the ids without locking a ring.
    rings: Mutex<Vec<(ThreadId, Arc<Mutex<ThreadRing>>)>>,
    /// The xxh3 of each file's bytes at its last read, for the crash report.
    inputs: Mutex<BTreeMap<PathBuf, u64>>,
}

impl SessionShared {
    /// The calling thread's ring, registered at its first event; `None` past `SESSION_THREAD_LIMIT` threads.
    fn ring_register(&self) -> Option<Arc<Mutex<ThreadRing>>> {
        let thread_id = std::thread::current().id();
        let mut rings = lock(&self.rings);
        if let Some((_, ring)) = rings.iter().find(|(known, _)| *known == thread_id) {
            return Some(Arc::clone(ring));
        }
        let thread = u8::try_from(rings.len()).ok()?;
        let ring = Arc::new(Mutex::new(ThreadRing::new(thread, RING_CAPACITY, TEXT_CAPACITY)));
        rings.push((thread_id, Arc::clone(&ring)));
        Some(ring)
    }

    /// Every registered thread's ring, in order of first event; the list is free again when this returns.
    fn rings_registered(&self) -> Vec<Arc<Mutex<ThreadRing>>> {
        lock(&self.rings).iter().map(|(_, ring)| Arc::clone(ring)).collect()
    }
}

/// The session the thread records into, and its ring once it recorded an event.
#[derive(Clone)]
struct ThreadSlot {
    session: Arc<SessionShared>,
    ring: Option<Arc<Mutex<ThreadRing>>>,
}

impl ThreadSlot {
    /// The session and the thread's ring in it, taken from the thread's last ring when that was this session's, so a
    /// worker running many jobs of one session registers once.
    fn parts(&mut self) -> Option<(&SessionShared, &Arc<Mutex<ThreadRing>>)> {
        if self.ring.is_none() {
            let ring = match last_ring_of(&self.session) {
                Some(ring) => ring,
                None => {
                    let ring = self.session.ring_register()?;
                    last_ring_store(&self.session, &ring);
                    ring
                }
            };
            self.ring = Some(ring);
        }
        Some((&self.session, self.ring.as_ref()?))
    }
}

/// A thread's last session and its ring in it.
type LastRing = (Weak<SessionShared>, Weak<Mutex<ThreadRing>>);

thread_local! {
    static CURRENT: RefCell<Option<ThreadSlot>> = const { RefCell::new(None) };
    /// The session and ring the thread last registered in, weak so an ended session frees its rings; the weak session
    /// keeps its address from being reused while this compares against it.
    static LAST_RING: RefCell<Option<LastRing>> = const { RefCell::new(None) };
}

fn last_ring_of(session: &Arc<SessionShared>) -> Option<Arc<Mutex<ThreadRing>>> {
    LAST_RING
        .try_with(|last| {
            let last = last.try_borrow().ok()?;
            let (last_session, ring) = last.as_ref()?;
            if !std::ptr::eq(last_session.as_ptr(), Arc::as_ptr(session)) {
                return None;
            }
            ring.upgrade()
        })
        .ok()
        .flatten()
}

fn last_ring_store(session: &Arc<SessionShared>, ring: &Arc<Mutex<ThreadRing>>) {
    let _ = LAST_RING.try_with(|last| {
        if let Ok(mut last) = last.try_borrow_mut() {
            *last = Some((Arc::downgrade(session), Arc::downgrade(ring)));
        }
    });
}

/// What to record of one event; the ring adds the time and the thread.
struct Record<'text> {
    kind: EventKind,
    level: Level,
    name: TraceName,
    arguments: [u64; 2],
    text: Option<&'text str>,
}

/// Records the event into the calling thread's session, a log event only at or below the session's level, then
/// gives `after` the session, the ring and its locked contents; `None` when nothing was recorded.
fn record<Output>(
    record: Record<'_>,
    after: impl FnOnce(&SessionShared, &Arc<Mutex<ThreadRing>>, &mut ThreadRing) -> Output,
) -> Option<Output> {
    CURRENT
        .try_with(|current| {
            let mut current = current.try_borrow_mut().ok()?;
            let slot = current.as_mut()?;
            if record.kind == EventKind::Log && record.level > slot.session.log_level {
                return None;
            }
            let (session, ring) = slot.parts()?;
            let timestamp_ns = session.clock.now_ns();
            let mut thread_ring = lock(ring);
            let mut arguments = record.arguments;
            if let Some(text) = record.text {
                let (offset, length) = thread_ring.text_push(text);
                arguments = [length, offset];
            }
            let event = Event {
                timestamp_ns,
                arguments,
                name: record.name,
                kind: record.kind,
                level: record.level as u8,
                has_text: record.text.is_some(),
                thread: thread_ring.thread,
            };
            thread_ring.event_push(event);
            if record.kind == EventKind::SpanBegin {
                thread_ring.stack.push(record.name);
            }
            Some(after(session, ring, &mut thread_ring))
        })
        .ok()
        .flatten()
}

/// A log event, recorded when the calling thread's session takes its level.
pub(crate) fn log_record(level: Level, name: TraceName, arguments: [u64; 2], text: Option<&str>) {
    record(Record { kind: EventKind::Log, level, name, arguments, text }, |_, _, _| ());
}

/// A counter's addition, recorded at every level as spans are.
pub(crate) fn counter_record(name: TraceName, value: u64) {
    let counter = Record { kind: EventKind::Counter, level: Level::Trace, name, arguments: [value, 0], text: None };
    record(counter, |_, _, _| ());
}

// --------------------------------------------------------------------------------------------------------- sessions

pub struct SessionOptions {
    pub clock: Arc<dyn Clock>,
    /// The probe `-compiler_fault` names: reaching it panics.
    pub fault_probe: Option<String>,
    pub log_level: crate::log::Level,
}

/// The events recorded on the calling thread, and on every thread running a job spawned under it, until `end`.
pub struct Session {
    shared: Arc<SessionShared>,
    /// The calling thread's session before this one, restored at `end`; `None` once restored.
    previous: Option<Option<ThreadSlot>>,
    thread_bound: PhantomData<*const ()>,
}

pub fn session_begin(options: SessionOptions) -> Session {
    let shared = Arc::new(SessionShared {
        clock: options.clock,
        fault_probe: options.fault_probe,
        log_level: options.log_level,
        rings: Mutex::new(Vec::new()),
        inputs: Mutex::new(BTreeMap::new()),
    });
    let previous = current_replace(Some(ThreadSlot { session: Arc::clone(&shared), ring: None }));
    Session { shared, previous: Some(previous), thread_bound: PhantomData }
}

/// Makes `slot` the calling thread's session and returns the one it replaces, first recording into that one the
/// counts the thread batches outside its ring, the interner's, so a count reaches only the session it was made in and
/// counts made outside every session reach none.
fn current_replace(slot: Option<ThreadSlot>) -> Option<ThreadSlot> {
    crate::intern::counters_record();
    CURRENT.with(|current| current.replace(slot))
}

impl Session {
    pub fn end(mut self) -> Trace {
        self.detach();
        Trace::collect(&self.shared, None)
    }

    fn detach(&mut self) {
        if let Some(previous) = self.previous.take() {
            current_replace(previous);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.detach();
    }
}

/// The calling thread's session, carried into a job spawned from it, `jobs::JobContext`.
#[derive(Clone)]
pub(crate) struct Inherited(Option<Arc<SessionShared>>);

pub(crate) fn inherited_capture() -> Inherited {
    Inherited(session_current())
}

/// Records the calling thread into the inherited session, or into none for a job spawned outside every session, until
/// the guard drops.
pub(crate) struct InheritedGuard {
    previous: Option<Option<ThreadSlot>>,
}

pub(crate) fn inherited_enter(inherited: &Inherited) -> InheritedGuard {
    let same = CURRENT.with(|current| match (current.borrow().as_ref(), &inherited.0) {
        (Some(slot), Some(session)) => Arc::ptr_eq(&slot.session, session),
        (None, None) => true,
        _ => false,
    });
    if same {
        return InheritedGuard { previous: None };
    }
    let slot = inherited.0.as_ref().map(|session| ThreadSlot { session: Arc::clone(session), ring: None });
    InheritedGuard { previous: Some(current_replace(slot)) }
}

/// Records the calling thread into no session until the guard drops.
pub(crate) fn session_leave() -> InheritedGuard {
    inherited_enter(&Inherited(None))
}

impl Drop for InheritedGuard {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            current_replace(previous);
        }
    }
}

// ------------------------------------------------------------------------------------------------------------ trace

/// One thread's kept text bytes; `offset` is the ring offset of `bytes[0]`.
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

/// A session's events in recording order per thread, threads in order of first event.
pub struct Trace {
    pub events: Vec<Event>,
    names: Vec<&'static str>,
    texts: Vec<TextRing>,
}

impl Trace {
    /// Every thread's events, or its last `last` of them merged by time and cut to the last `last` overall.
    fn collect(shared: &SessionShared, last: Option<usize>) -> Self {
        let rings = shared.rings_registered();
        let mut events: Vec<Event> = Vec::new();
        let mut texts = Vec::with_capacity(rings.len());
        for ring in &rings {
            let ring = lock(ring);
            let skip = last.map_or(0, |last| ring.events.len().saturating_sub(last));
            events.extend(ring.events_ordered().skip(skip));
            texts.push(ring.text_ordered());
        }
        if let Some(last) = last {
            events.sort_by_key(|event| (event.timestamp_ns, event.thread));
            events.drain(..events.len().saturating_sub(last));
        }
        Self { events, names: names_snapshot(), texts }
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

    /// The Chrome trace format, which Perfetto loads: spans as `B` and `E`, log events as thread instants, counters
    /// as `C` events of their running total in time order, `ts` in microseconds.
    pub fn chrome_json(&self) -> String {
        let totals = self.counter_totals();
        let events: Vec<serde_json::Value> = self
            .events
            .iter()
            .zip(totals)
            .map(|(event, total)| {
                let mut value = serde_json::json!({
                    "name": self.name(event),
                    "ts": event.timestamp_ns as f64 / 1000.0,
                    "pid": 1,
                    "tid": event.thread,
                });
                let (phase, arguments) = match event.kind {
                    EventKind::SpanBegin => ("B", Some(serde_json::json!({ "argument": event.arguments[0] }))),
                    EventKind::SpanEnd => ("E", None),
                    EventKind::Log => ("i", Some(self.log_arguments(event))),
                    EventKind::Counter => ("C", Some(serde_json::json!({ "value": total }))),
                };
                value["ph"] = phase.into();
                if event.kind == EventKind::Log {
                    value["s"] = "t".into();
                }
                if let Some(arguments) = arguments {
                    value["args"] = arguments;
                }
                value
            })
            .collect();
        serde_json::json!({ "traceEvents": events, "displayTimeUnit": "ns" }).to_string()
    }

    /// Beside each event, a counter's total once it was added, over every thread's additions by time, those of one time
    /// by thread and then in ring order, which the stable sort keeps; 0 beside any other event.
    fn counter_totals(&self) -> Vec<u64> {
        let mut order: Vec<usize> =
            (0..self.events.len()).filter(|&index| self.events[index].kind == EventKind::Counter).collect();
        order.sort_by_key(|&index| (self.events[index].timestamp_ns, self.events[index].thread));
        let mut running: BTreeMap<u32, u64> = BTreeMap::new();
        let mut totals = vec![0; self.events.len()];
        for index in order {
            let event = &self.events[index];
            let total = running.entry(event.name.0).or_default();
            *total = total.wrapping_add(event.arguments[0]);
            totals[index] = *total;
        }
        totals
    }

    fn log_arguments(&self, event: &Event) -> serde_json::Value {
        let level = Level::from_index(event.level).map_or("unknown", Level::name);
        match self.text(event) {
            Some(text) => serde_json::json!({ "level": level, "text": text }),
            None if event.has_text => serde_json::json!({ "level": level, "text": null }),
            None => serde_json::json!({ "level": level, "arguments": event.arguments }),
        }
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
                value["level"] = Level::from_index(event.level).map_or("unknown", Level::name).into();
                match self.text(event) {
                    Some(text) => value["text"] = text.into(),
                    None if event.has_text => value["text"] = serde_json::Value::Null,
                    None => value["arguments"] = serde_json::json!(event.arguments),
                }
            }
            EventKind::SpanBegin | EventKind::Counter => value["argument"] = event.arguments[0].into(),
            EventKind::SpanEnd => {}
        }
        value
    }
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

/// The last `CRASH_EVENT_COUNT` events of the calling thread's session, `None` outside one.
pub(crate) fn crash_events() -> Option<Trace> {
    let session = session_current()?;
    Some(Trace::collect(&session, Some(CRASH_EVENT_COUNT)))
}

/// Whether the calling thread records into a session: the compiler is running, and a simulated read is a fault point.
pub fn session_is_active() -> bool {
    session_current().is_some()
}

/// The calling thread's session, `None` outside one or while its slot is borrowed.
fn session_current() -> Option<Arc<SessionShared>> {
    CURRENT.try_with(|current| current.try_borrow().ok()?.as_ref().map(|slot| Arc::clone(&slot.session))).ok().flatten()
}

/// Every thread's open spans in the calling thread's session. The panic hook calls this, and it waits for each lock it
/// takes: a thread holds the ring list, a ring or the names only for a few copies that cannot panic outside `record`,
/// and a panic inside `record` finds no session here, its slot being borrowed, so the hook never waits for its own
/// thread. It holds one lock at a time, so threads that panic together wait for each other and none loses a stack.
pub(crate) fn stacks_snapshot() -> Vec<ThreadStack> {
    let Some(session) = session_current() else {
        return Vec::new();
    };
    let stacks: Vec<(u8, Vec<TraceName>)> = session
        .rings_registered()
        .iter()
        .map(|ring| {
            let ring = lock(ring);
            (ring.thread, ring.stack.clone())
        })
        .collect();
    // Read after the stacks, so every name on them is registered.
    let names = names_snapshot();
    let probe_name = |name: TraceName| names.get(name.0 as usize).copied().unwrap_or_default();
    stacks
        .into_iter()
        .map(|(thread, stack)| ThreadStack { thread, probes: stack.into_iter().map(probe_name).collect() })
        .collect()
}

/// Keeps the hash of a file the calling thread's session read, for the crash report; outside a session, nothing. The
/// lock is taken for the insert alone, so jobs that read side by side hash side by side.
pub(crate) fn input_record(path: &Path, bytes: &[u8]) {
    if let Some(session) = session_current() {
        let hash = xxhash_rust::xxh3::xxh3_64(bytes);
        let path = path.to_path_buf();
        lock(&session.inputs).insert(path, hash);
    }
}

/// Each file the calling thread's session read, with the xxh3 of its bytes, in path order.
pub(crate) fn inputs_snapshot() -> Vec<(PathBuf, u64)> {
    session_current().map_or_else(Vec::new, |session| {
        lock(&session.inputs).iter().map(|(path, hash)| (path.clone(), *hash)).collect()
    })
}

// ------------------------------------------------------------------------------------------------------------ spans

/// Closes its span when dropped.
pub struct SpanGuard {
    name: TraceName,
    /// The thread's open spans below this one; `None` when the span recorded nothing.
    depth: Option<usize>,
    ring: Option<Arc<Mutex<ThreadRing>>>,
}

impl Drop for SpanGuard {
    fn drop(&mut self) {
        let (Some(depth), Some(ring)) = (self.depth, self.ring.take()) else {
            return;
        };
        let span_end =
            Record { kind: EventKind::SpanEnd, level: Level::Trace, name: self.name, arguments: [0, 0], text: None };
        record(span_end, |_, _, _| ());
        lock(&ring).stack.truncate(depth);
    }
}

/// Opens a span and injects the session's fault there, inside the span, so its unwinding closes it; `probe!` registers
/// the name once per call site.
pub fn span_begin(name: TraceName, argument: u64) -> SpanGuard {
    let span_begin =
        Record { kind: EventKind::SpanBegin, level: Level::Trace, name, arguments: [argument, 0], text: None };
    let recorded = record(span_begin, |session, ring, thread_ring| {
        let fault = session.fault_probe.as_deref().is_some_and(|probe| probe == name_text(name));
        (thread_ring.stack.len() - 1, Arc::clone(ring), fault)
    });
    let Some((depth, ring, fault)) = recorded else {
        return SpanGuard { name, depth: None, ring: None };
    };
    let span = SpanGuard { name, depth: Some(depth), ring: Some(ring) };
    if fault {
        panic!("fault injected at probe {}", name_text(name));
    }
    span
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut ring = ThreadRing::new(0, 4, 8);
        for timestamp in 0..6 {
            ring.event_push(event_at(timestamp));
        }
        let kept: Vec<u64> = ring.events_ordered().map(|event| event.timestamp_ns).collect();
        assert_eq!(kept, [2, 3, 4, 5]);
    }

    #[test]
    fn ring_text_keeps_newest_bytes_with_their_offsets() {
        let mut ring = ThreadRing::new(0, 4, 8);
        assert_eq!(ring.text_push("abcdef"), (0, 6));
        assert_eq!(ring.text_push("ghij"), (6, 4));
        let text = ring.text_ordered();
        assert_eq!(text.offset, 2);
        assert_eq!(text.bytes, b"cdefghij");
    }

    #[test]
    fn ring_text_cuts_at_character_boundary() {
        let mut ring = ThreadRing::new(0, 4, 5);
        assert_eq!(ring.text_push("ääää"), (0, 4));
    }

    struct ZeroClock;

    impl Clock for ZeroClock {
        fn now_ns(&self) -> u64 {
            0
        }
    }

    #[test]
    fn thread_reentering_session_reuses_its_ring() {
        let session =
            session_begin(SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace });
        let name = name_register("trace.unit.reenter");
        counter_record(name, 1);
        let first = last_ring_of(&session.shared).map(|ring| Arc::as_ptr(&ring));
        CURRENT.with(|current| {
            if let Some(slot) = current.borrow_mut().as_mut() {
                slot.ring = None;
            }
        });
        counter_record(name, 2);
        assert_eq!(lock(&session.shared.rings).len(), 1);
        assert_eq!(last_ring_of(&session.shared).map(|ring| Arc::as_ptr(&ring)), first);
        assert!(first.is_some());
        assert_eq!(session.end().events.len(), 2);
    }

    #[test]
    fn last_ring_of_other_session_is_none() {
        let options = || SessionOptions { clock: Arc::new(ZeroClock), fault_probe: None, log_level: Level::Trace };
        let first = session_begin(options());
        counter_record(name_register("trace.unit.other"), 1);
        drop(first.end());
        let second = session_begin(options());
        assert!(last_ring_of(&second.shared).is_none());
        drop(second.end());
    }

    #[test]
    fn name_register_returns_first_id_for_same_name() {
        let first = name_register("trace.unit.same");
        assert_eq!(name_register("trace.unit.same"), first);
        assert_eq!(name_text(first), "trace.unit.same");
    }
}
