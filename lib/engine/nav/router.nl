//! Paths found off the main thread and answered in a fixed tick.
//!
//! What is asked in tick `n` is answered in tick `n + delay_ticks`, never earlier and never later, over the grid as it
//! stood in tick `n`. So the game's outcome is the same with any number of threads on any machine: a slow one waits in
//! `tick`, and `waited` in `context.live` says how long.
//!
//! ```nya
//! let ticket := router.ask(.{ from, to })!;
//! // each tick
//! router.tick(&grid);
//! switch router.answer(ticket) {
//!     case .waiting(_): {};
//!     case .found(path): { walker.path_copy(path.cells); };  // it lasts `kept_ticks`
//!     case .refused(why): { walker.think(why); };
//!     case .expired: { walker.ask_again(); };
//! }
//! ```
//!
//! A router is a part of a rewind: going back puts its questions back and searches them again, over the grid they were
//! asked over. A saved game holds none. A ticket from before it is `.expired`, and its question is asked again.
scope router;

const .{ arena, convert, error, hash, live, log, math, meta, thread } := scope "std";
const atomic := scope "std/atomic";
const grids := scope "engine/nav/grid";
const .{ Cell, Content, Contents, CopyError, Grid, Options, Path, Refusal, Search } := grids;
const values := scope "engine/world/value";

const ASKED: u64 = 0;
const THIS_TICK: u64 = 1;
const FOUND: u64 = 2;
const REFUSED: u64 = 3;
const EXPANDED: u64 = 4;
const WAITED: u64 = 5;
const TURNED_AWAY: u64 = 6;
const ROUTER: live.Kind = .{
    name = "nav router",
    numbers = .{
        .{ name = "asked" },
        .{ name = "asked this tick", bound = .refuses },
        .{ name = "found" },
        .{ name = "refused" },
        .{ name = "expanded cells" },
        .{ name = "waited", unit = .nanoseconds },
        .{ name = "turned away" },
    },
    links = .{ "grid" },
};

pub const RouterOptions := struct {
    /// How many ticks after its question an answer comes.
    delay_ticks: u64 = 2;
    /// How many ticks an answer stays readable, the one it comes in included.
    kept_ticks: u64 = 1;
    /// How many questions one tick takes. The rest are turned away and ask again.
    questions_max: u32 = 64;
    /// 0 searches inside `tick`, with the same answers.
    threads_count: u32 = 2;
    /// How many cells a path may have, and so how much memory each thread keeps for the paths of a tick. A longer one
    /// is refused as `.out_of_memory`, whichever thread searched it. `.none` is the grid's cell count, so no
    /// route is refused for its length.
    path_cells_max: ?u32 = .none;
    /// The tick the game stands at, so a ticket of a loaded game is not taken for a new one.
    tick: u64 = 0;
    name: String = "";
} requires delay_ticks > 0 and kept_ticks > 0 and questions_max > 0;

/// One path wanted. Its budget is `options.expanded_max`, in cells and not in time.
pub const Question := struct {
    from: Cell;
    to: Cell;
    options: Options = .{};
};

/// The place of a question. Plain numbers, so a saved game holds it.
pub const Ticket := struct {
    tick: u64;
    index: u32;
};

pub const Answer := union {
    /// For this many ticks more.
    waiting: u64;
    /// Readable as long as `RouterOptions.kept_ticks` says.
    found: Path;
    refused: Refusal;
    /// Its time to be read is over, or it was asked of another router.
    expired;
};

/// The questions of one tick with the grid of that tick. A thread writes only the answers of its own share, and the
/// main thread reads them once every thread has posted `finished`.
@synchronizes
const Batch := struct {
    grid: Grid;
    questions: Slice(*mut Question);
    count: u32 = 0;
    answers: Slice(*mut Result(Path, Refusal));
    /// One a thread, so the threads never share an arena. Each holds the paths of every question, whichever thread the
    /// questions fall to.
    memories: Slice(*mut arena.Arena);
    /// How many cells a path of the batch may have, which its memories are sized for.
    path_cells_max: u32;
    /// The next question no thread has taken.
    next: atomic.Atomic(u32) = .{};
    finished: thread.Semaphore;
    is_sent: b8 = false;
    /// Whether every thread was waited for.
    is_answered: b8 = false;
};

const Work := struct {
    batch: *mut Batch;
};

const Worker := struct {
    thread: ?thread.Thread = .none;
    work: thread.Channel(Work);
    search: Search;
};

pub const Router := struct {
    options: RouterOptions;
    now: u64;
    batches: Slice(*mut Batch);
    workers: Slice(*mut Worker);
    /// The searches of `tick` itself, when there is no thread.
    search: Search;
    /// The grids that copies hold.
    contents: Contents(u8);
    object: live.Object = .{};
};

/// The router lives in `memory`, which its threads also start from, until `destroy`.
pub const Router.create := fn(
    memory: *mut arena.Arena,
    grid: *Grid,
    options: RouterOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(*mut Router, error.Error) {
    let router := memory.push_uninitialized(Router, 1)!.start;
    *router = .{
        options,
        now = options.tick,
        batches = memory.push_uninitialized(Batch, options.delay_ticks + options.kept_ticks)!,
        workers = memory.push_uninitialized(Worker, options.threads_count)!,
        search = Search.create(memory, grid, site)!,
        contents = Contents(u8).create(memory),
        object = context.live.open(&ROUTER, options.name, site),
    };
    context.live.link_set(router.object, 0, grid.object);
    context.live.capacity_set(router.object, THIS_TICK, options.questions_max);
    if let .error(refused) := router.start(memory, grid, site) {
        router.destroy();
        return .error(refused);
    }
    return router;
};

/// Makes the batches and the workers one by one, each counted only once it is there, so `destroy` can end a router that
/// got only so far.
const Router.start := fn(
    router: *mut Router,
    memory: *mut arena.Arena,
    grid: *Grid,
    site: meta.Location,
) -> Result(void, error.Error) {
    let questions_max := router.options.questions_max;
    let shares := math.max(router.options.threads_count, 1);
    // Every question may end in a path of `path_cells_max` cells, by default of as many cells as the grid has, so no
    // route is refused for its length; address space only until it does. Which
    // thread takes a question is left to the threads, so each one's memory holds all of them.
    let cells := u64.(grid.width) * grid.height;
    let path_cells_default := convert.saturate(u32, cells);
    let path_cells := math.min(cells, u64.(router.options.path_cells_max.or(path_cells_default)));
    let share_bytes := (u64.(questions_max) + 1) * path_cells * meta.size_of(Cell);

    let batches_count := router.batches.count;
    router.batches.count = 0;
    let workers_count := router.workers.count;
    router.workers.count = 0;
    for index in 0 .. batches_count {
        let questions := memory.push_uninitialized(Question, questions_max)!;
        let answers := memory.push_uninitialized(Result(Path, Refusal), questions_max)!;
        let mut memories := memory.push_uninitialized(arena.Arena, shares)!;
        memories.count = 0;
        let finished := thread.Semaphore.create(.{ name = "nav router's batch" }, site)!;
        let mut is_kept := false;
        defer if not is_kept { finished.destroy(); }
        let own := Grid.create(
            memory,
            .{ width = grid.width, height = grid.height, name = "nav router's copy" },
            site,
        )!;
        is_kept = true;
        router.batches.count = index + 1;
        let batch := &mut router.batches[index];
        *batch = .{
            grid = own,
            questions,
            answers,
            memories,
            path_cells_max = convert.exact(u32, path_cells),
            finished,
        };
        for share in 0 .. shares {
            let paths := arena.Arena.create(.{ name = "nav router's paths", capacity_bytes = share_bytes }, site)!;
            batch.memories.count = share + 1;
            batch.memories[share] = paths;
        }
    }

    for index in 0 .. workers_count {
        let search := Search.create(memory, grid, site)!;
        let mut is_kept := false;
        defer if not is_kept { search.destroy(); }
        let work := thread.Channel.create(Work, batches_count, .{ name = "nav router's work" }, site)!;
        is_kept = true;
        router.workers.count = index + 1;
        router.workers[index] = .{ work, search };
    }
    for index in 0 .. workers_count {
        let worker := &mut router.workers[index];
        let work := worker.work;
        let search := &mut worker.search;
        let running := thread.start(
            .{ name = f"nav router {index}", context = context.for_thread(.{}) },
            fn[work, search, index]() {
                while let .some(next) := work.receive() limit none {
                    next.batch.share_answer(search, index);
                    next.batch.finished.post();
                }
            },
            site,
        )!;
        worker.thread = .some(running);
    }
};

/// Lets the threads finish what they have, and joins them.
#resource.Release
pub const Router.destroy := fn(router: *mut Router) {
    for worker in router.workers {
        worker.work.close();
        if let .some(running) := worker.thread {
            running.join();
        }
        worker.work.destroy();
        worker.search.destroy();
    }
    for batch in router.batches {
        batch.finished.destroy();
        batch.grid.destroy();
        for own in batch.memories {
            own.destroy();
        }
    }
    router.search.destroy();
    context.live.close(router.object);
};

/// Asks in the current tick. `.full` when `questions_max` others did already: ask again in the next one.
pub const Router.ask := fn(router: *mut Router, question: Question) -> Result(Ticket, union { full; }) {
    let batch := router.batch_of(router.now);
    if batch.count == router.options.questions_max {
        context.live.add(router.object, TURNED_AWAY);
        return .error(.full);
    }
    let index := batch.count;
    batch.questions[index] = question;
    batch.count += 1;
    context.live.add(router.object, ASKED);
    context.live.set(router.object, THIS_TICK, batch.count);
    return Ticket.{ tick = router.now, index };
};

/// Ends the tick: sends its questions off over `grid` as it stands, and waits for those now due.
pub const Router.tick := fn(router: *mut Router, grid: *Grid) {
    @trace("nav.router.tick") {
        let batch := router.batch_of(router.now);
        if batch.count > 0 {
            if batch.grid.revision != grid.revision {
                batch.grid.copy_from(grid);
            }
            router.send(batch);
        }

        router.now += 1;
        // The batch of the first ticks after the start never was, and nobody waits for one that was not sent.
        if router.now >= router.options.tick + router.options.delay_ticks {
            router.batch_wait(router.batch_of(router.now - router.options.delay_ticks));
        }

        // The slot of the new tick held answers nobody may read any more.
        let next := router.batch_of(router.now);
        next.clear();
        context.live.set(router.object, THIS_TICK, 0);
    }
};

const Router.batch_of := fn(router: *mut Router, tick: u64) -> *mut Batch {
    return &mut router.batches[tick % router.batches.count];
};

/// Without threads it answers at once.
const Router.send := fn(router: *mut Router, batch: *mut Batch) {
    batch.is_sent = true;
    batch.next.store(0, .relaxed);
    for worker in router.workers {
        let sent := worker.work.send(.{ batch });
        assert sent is .value(_);
    }
    if router.workers.count == 0 {
        batch.share_answer(&mut router.search, 0);
    }
};

/// Waits until no thread works on the batch.
const Router.finish := fn(router: *mut Router, batch: *mut Batch) {
    if batch.is_sent and not batch.is_answered {
        for _ in 0 .. router.workers.count {
            batch.finished.wait();
        }
        batch.is_answered = true;
    }
};

const Batch.clear := fn(batch: *mut Batch) {
    batch.count = 0;
    batch.is_sent = false;
    batch.is_answered = false;
    for own in batch.memories {
        own.reset();
    }
};

const Router.batch_wait := fn(router: *mut Router, batch: *mut Batch) {
    if not batch.is_sent {
        return;
    }
    @trace("nav.router.wait") {
        let since := context.clock.elapsed();
        router.finish(batch);
        let waited := context.clock.elapsed() - since;
        context.live.add(router.object, WAITED, convert.saturate(u64, waited.nanoseconds()));
    }
    for index in 0 .. batch.count {
        switch batch.answers[index] {
            case .value(path): {
                context.live.add(router.object, FOUND);
                context.live.add(router.object, EXPANDED, path.expanded);
            };
            case .error(refusal): {
                context.live.add(router.object, REFUSED);
                let question := batch.questions[index];
                log.debug("no path", .{ from = question.from, to = question.to, why = refusal });
            };
        }
    }
};

/// Answers questions as they come, each thread taking the next none has taken: a search that runs long holds one
/// thread, and the others go on with the rest. The answer to a question does not depend on which thread gave it. It
/// goes in the memory of `first`, the thread's own.
const Batch.share_answer := fn(batch: *mut Batch, search: *mut Search, first: u32) {
    @trace("nav.router.batch") {
        search.grid = &batch.grid;
        let mut index := batch.next.add(1, .relaxed);
        while index < batch.count limit none {
            let question := &batch.questions[index];
            let mut options := question.options;
            options.cells_max = .some(math.min(options.cells_max.or(batch.path_cells_max), batch.path_cells_max));
            batch.answers[index] = search.path(&mut batch.memories[first], question.from, question.to, options);
            index = batch.next.add(1, .relaxed);
        }
    }
};

// GOING BACK

const BatchCopy := struct {
    questions: Slice(*mut Question);
    count: u32 = 0;
    is_sent: b8 = false;
    /// The grid of one that was sent.
    grid: ?*mut Content(u8) = .none;
};

/// The questions of one moment that wait or whose answers can be read, and no answers: they follow from the rest.
pub const RouterCopy := struct {
    now: u64 = 0;
    batches: Slice(*mut BatchCopy);
    is_whole: b8 = false;
};

pub const Router.Copy := RouterCopy;

pub const Router.copy_create := fn(router: *Router, memory: *mut arena.Arena) -> Result(RouterCopy, error.Error) {
    let batches := memory.push_uninitialized(BatchCopy, router.batches.count)!;
    for batch in batches {
        *batch = .{ questions = memory.push_uninitialized(Question, router.options.questions_max)! };
    }
    return .value(.{ batches });
};

pub const Router.copy_destroy := fn(copy: *mut RouterCopy) {
    copy.is_whole = false;
    for batch in copy.batches {
        if let .some(content) := batch.grid {
            content.release();
        }
        batch.grid = .none;
    }
};

pub const Router.copy_take := fn(router: *mut Router, copy: *mut RouterCopy) -> Result(void, error.Error) {
    Router.copy_destroy(copy);
    for index in 0 .. router.batches.count {
        let batch := &router.batches[index];
        let kept := &mut copy.batches[index];
        kept.count = batch.count;
        kept.is_sent = batch.is_sent;
        grids.elements_copy(kept.questions[0 .. batch.count], batch.questions[0 .. batch.count]);
        if batch.is_sent {
            switch router.contents.hold(batch.grid.revision, batch.grid.costs) {
                case .value(content): { kept.grid = .some(content); };
                case .error(refused): {
                    Router.copy_destroy(copy);
                    return .error(refused);
                };
            }
        }
    }
    copy.now = router.now;
    copy.is_whole = true;
};

pub const Router.copy_ready := fn(_: *mut Router, copy: *RouterCopy) -> Result(void, error.Error) {
    if not copy.is_whole {
        return .error(error.create(CopyError.nothing_kept, "the copy holds no moment of the router"));
    }
};

/// Drops the work under way and asks again. Answers that could be read then can be read when it returns.
pub const Router.copy_restore := fn(router: *mut Router, copy: *RouterCopy) {
    @trace("nav.router.restore") {
        for batch in router.batches {
            router.finish(batch);
            batch.clear();
        }
        router.now = copy.now;
        for index in 0 .. router.batches.count {
            let batch := &mut router.batches[index];
            let kept := &copy.batches[index];
            batch.count = kept.count;
            grids.elements_copy(batch.questions[0 .. kept.count], kept.questions[0 .. kept.count]);
            if let .some(content) := kept.grid {
                batch.grid.costs_put(content);
                router.send(batch);
            }
        }
        for age in router.options.delay_ticks .. router.batches.count {
            if router.now >= router.options.tick + age {
                router.finish(router.batch_of(router.now - age));
            }
        }
        context.live.set(router.object, THIS_TICK, router.batch_of(router.now).count);
    }
};

pub const Router.digest := fn(router: *Router) -> u64 {
    let mut hasher := hash.Hasher.create(router.now);
    for batch in router.batches {
        hasher.write_word(batch.count);
        hasher.write_word(if batch.is_sent { batch.grid.revision } else { 0 });
        for index in 0 .. batch.count {
            values.digest(&mut hasher, &batch.questions[index]);
        }
    }
    return hasher.finish();
};

pub const Router.answer := fn(router: *Router, ticket: Ticket) -> Answer {
    if ticket.tick > router.now {
        return .expired;
    }
    let age := router.now - ticket.tick;
    if age < router.options.delay_ticks {
        return .waiting(router.options.delay_ticks - age);
    }
    let batch := &router.batches[ticket.tick % router.batches.count];
    if age >= router.batches.count or ticket.tick < router.options.tick or ticket.index >= batch.count {
        return .expired;
    }
    return switch batch.answers[ticket.index] {
        case .value(path): { .found(path) };
        case .error(refusal): { .refused(refusal) };
    };
};

/// Every question whose answer can be read now, with it, for a window that lists the refused ones.
pub const Router.answers := fn(router: *Router) -> Answers {
    return .{ router, tick = router.now - math.min(router.now - router.options.tick, router.batches.count - 1) };
};

pub const Answers := struct {
    router: *Router;
    tick: u64;
    index: u32 = 0;
};

pub const Answers.Item := (Question, Answer);

pub const Answers.walk := fn(answers: Answers) -> Answers {
    return answers;
};

pub const Answers.next := fn(answers: *mut Answers) -> ?(Question, Answer) {
    let router := answers.router;
    while answers.tick + router.options.delay_ticks <= router.now limit iterations router.batches.count + 1 {
        let batch := &router.batches[answers.tick % router.batches.count];
        if answers.index < batch.count {
            let ticket: Ticket = .{ tick = answers.tick, index = answers.index };
            answers.index += 1;
            return .some((batch.questions[ticket.index], router.answer(ticket)));
        }
        answers.tick += 1;
        answers.index = 0;
    }
    return .none;
};
