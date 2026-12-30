//! What a solver calls back into while it steps: its tasks, its veto on one contact, its memory and its words.
//!
//! C hands each callback a pointer nobody can check. These read the context instead, which `c.callback` installs before
//! the body runs, R-227: `context.physics` is the stage of the world that steps. Nothing here is global.
//!
//! An arena takes pushes from one thread, and a solver calls on several at once. So a context that several may run in
//! holds sealed arenas, where a push fails instead of racing, and what has to push has a context under a lock.
scope wiring;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const atomic := scope "std/atomic";
const contexts := scope "std/context";
const convert := scope "std/convert";
const job := scope "std/job";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const raw := scope "std/os/raw";
const sealed := scope "engine/sealed";
const terms := scope "engine/physics/terms";
const text := scope "std/text";
const thread := scope "std/thread";

/// The most tasks one step of either solver hands out, `B2_MAX_TASKS`.
pub const TASKS_MAX: u64 = 256;
/// The most workers either solver steps on.
pub const WORKERS_MAX: u32 = 32;

/// The library's place in the context. Empty but inside a solver's callback, and for `words` in the main thread's.
#context.Field.{ name = "physics" }
pub const Wiring := struct {
    stage: ?*mut Stage = .none;
    memory: ?*mut SolverMemory = .none;
    /// Only while one of the two asks its solver something.
    query: ?*mut Query = .none;
    drawing: ?*mut Drawing = .none;
    words: ?*mut Words = .none;
};

/// What the callbacks of one world read. It stays where it is while the world lives, since the solver keeps its
/// context.
pub const Stage := struct {
    /// For what a solver asks on any worker. Nothing can be pushed there.
    context: contexts.Context;
    /// For a task's beginning and end, which both solvers ask for on the thread that steps alone. That thread's own
    /// arenas and place among the jobs stand in it for the step, since a wait there may run any job that waits outside.
    stepper: contexts.Context;
    arenas: sealed.Sealed;
    /// Where the tasks run. `.none`, as for a step on one worker, runs each where it is made, one after another.
    jobs: ?*mut job.Pool;
    tasks: Task[TASKS_MAX];
    tasks_count: atomic.Atomic(u32);
    /// One for each body the solver has a slot for, by its index. Written between steps, read by every worker in one.
    passages: Slice(*Passage);
};

pub const Stage.create := fn(
    jobs: ?*mut job.Pool,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(*mut Stage, arena.OutOfMemory) {
    let stage := memory.push(Stage)!;
    stage.arenas = sealed.Sealed.create(site)!;
    stage.jobs = jobs;
    stage.passages = .{};
    stage.context = stage.arenas.context_make();
    stage.context.physics = .{ stage = .some(stage) };
    stage.stepper = stage.arenas.context_make();
    stage.stepper.physics = .{ stage = .some(stage) };
    return stage;
};

/// After the world is gone.
pub const Stage.destroy := fn(stage: *mut Stage, site: meta.Location) {
    if let .some(second) := &mut stage.stepper.scratch.second {
        second.destroy(site);
        stage.stepper.scratch.second = .none;
    }
    stage.arenas.destroy(site);
};

/// On the thread that is about to step, before every step.
pub const Stage.begin := fn(stage: *mut Stage, passages: Slice(*Passage)) {
    stage.passages = passages;
    stage.tasks_count.store(0, .relaxed);
    stage.stepper.allocator = context.allocator;
    stage.stepper.temporary = context.temporary;
    stage.stepper.tracing = context.tracing;
    stage.stepper.job = context.job;
    stage.stepper.thread.index = context.thread.index;
    stage.stepper.thread.name = context.thread.name;
    stage.stepper.thread.record = context.thread.record;
};

// TASKS

/// A part of a step that the solver wants run, by whom does not matter: both solvers give the same step however their
/// tasks are ordered or spread.
pub const Task := struct {
    run: ?c_fn(fn(argument: ?*mut u8)) = .none;
    argument: ?*mut u8 = .none;
    ticket: job.Ticket = .{};
};

/// Hands `run` to the pool, or runs it here and answers `.none`, by which the solver knows that it is done.
pub const Stage.task_begin := fn(stage: *mut Stage, run: c_fn(fn(argument: ?*mut u8)), argument: ?*mut u8) -> ?*mut u8 {
    if let .some(jobs) := stage.jobs {
        let place := stage.tasks_count.add(1, .relaxed);
        // Never run here for want of room: a solver's worker spins until the thread that hands it out goes on.
        assert place < TASKS_MAX;
        let task := &mut stage.tasks[place];
        task.run = .some(run);
        task.argument = argument;
        task.ticket = jobs.submit(task_run, task, .{ waits_outside = true });
        return .some(raw.typed(u8, task));
    }
    run(argument);
    return .none;
};

/// Waits for the task, and runs it when nobody has begun it, so a step on a worker of the pool cannot starve itself.
pub const Stage.task_end := fn(stage: *mut Stage, task: ?*mut u8) {
    if let .some(begun) := task and let .some(jobs) := stage.jobs {
        jobs.wait(raw.typed(Task, begun).ticket);
    }
};

const task_run := fn(task: *mut Task) {
    if let .some(run) := task.run {
        run(task.argument);
    }
};

// ONE WAY

/// What the veto on a contact needs to know of a body.
pub const Passage := struct {
    /// Where to a body passes through this one freely, of length 1, zero for a body that is solid from every side.
    through: f32x3 = .{};
    /// Whether this body falls through what it could stand on.
    is_dropping: b8 = false;
};

/// Whether `surface` holds back a mover of this velocity, `normal` pointing from the surface to the mover. A mover on
/// its way through is let pass, and so is one that overlaps the surface from the open side.
pub const Passage.holds := fn(surface: *Passage, mover: *Passage, velocity: f32x3, normal: f32x3) -> b8 {
    if surface.through == f32x3.{} {
        return true;
    }
    if mover.is_dropping or math.dot(velocity, surface.through) > 0.0 {
        return false;
    }
    return math.dot(normal, surface.through) >= 0.0;
};

/// The passage of the body with the solver's `index`, which is solid where no table reaches it.
pub const passage_of := fn(index: u64) -> Passage {
    if let .some(stage) := context.physics.stage and index < stage.passages.count {
        return stage.passages[index];
    }
    return .{};
};

// ASKED BETWEEN STEPS

/// Which body stands at a point.
pub const Query := struct {
    /// In metres.
    point: f32x3;
    /// The solver's index of the first one met.
    body: ?u64 = .none;
};

/// Where a solver's picture is written. `is_full` says that the list found no memory and the picture is cut short.
pub const Drawing := struct {
    shapes: *mut list.DynamicArray(terms.Drawn);
    units: f32;
    is_full: b8 = false;
};

pub const draw := fn(shape: terms.Drawn) {
    if let .some(drawing) := context.physics.drawing and not drawing.is_full {
        drawing.is_full = drawing.shapes.push(shape) is .error(_);
    }
};

/// World units for a metre in the picture being written.
pub const drawing_units := fn() -> f32 {
    return if let .some(drawing) := context.physics.drawing { drawing.units } else { 1.0 };
};

/// Blue in the low byte, then green and red, as either solver gives a colour. Box2D hands on a shape's `customColor` as
/// it is, so the byte above them may hold anything. All bits are kept, since C leaves it to the target whether the number
/// of an enum has a sign.
pub const color_of := fn(color: $C) -> u32 {
    return convert.truncate(u32, meta.enum_value(color));
};

pub const draw_words := fn(at: f32x3, words: *u8, color: u32) {
    if let .value(told) := text.from_c(words) {
        draw(.words(.{ at, name = terms.Name.of(told), color }));
    }
};

// MEMORY

/// A solver's whole memory in one arena, so that a copy of the arena is a copy of the solver. Both libraries take one
/// allocator for the process, so one world at a time lives in it.
pub const SolverMemory := struct {
    memory: arena.Arena;
    context: contexts.Context;
    arenas: sealed.Sealed;
    /// Held by whoever takes a block that is new. Outside the arena, since a restore writes the arena's bytes under it.
    lock: thread.SpinLock;
    /// By the class of a block's size, the head of a list of the free blocks of that class: the offset of the first one
    /// from the arena's start, 0 for none, with a count of how often the head changed in the 16 bits above, so a block
    /// that left and came back is not taken for one that never went. Each free block holds the offset of the next in
    /// its first word. Both stand in the arena itself, so a restore brings the lists back with the blocks.
    free: Slice(*mut atomic.Atomic(u64));
};

/// The widest alignment either library asks for.
pub const ALIGNMENT_MAX: s32 = 64;

@align(64)
const Block := struct {
    bytes: u8[64];
};

const CLASSES_COUNT: u64 = 160;

/// A free list's head holds the offset in its low 48 bits and the count of changes above them.
const FREE_OFFSET_MASK: u64 = (u64.(1) << 48) - 1;
const FREE_COUNT_STEP: u64 = u64.(1) << 48;

pub const SolverMemory.create := fn(
    capacity_bytes: u64,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(*mut SolverMemory, arena.OutOfMemory) {
    let made := memory.push(SolverMemory)!;
    made.memory = arena.Arena.create(.{ name = "physics solver", capacity_bytes }, site)!;
    defer(.error) made.memory.destroy(site);
    // First in the arena, so no block is at offset 0, which a list's head says for none.
    made.free = made.memory.push_slice(atomic.Atomic(u64), CLASSES_COUNT)!;
    made.arenas = sealed.Sealed.create(site)!;
    made.context = made.arenas.context_make();
    made.context.physics = .{ memory = .some(made) };
    return made;
};

pub const SolverMemory.destroy := fn(solver: *mut SolverMemory, site: meta.Location) {
    solver.memory.destroy(site);
    solver.arenas.destroy(site);
};

/// Traps when the arena is full: a solver that finds no memory in the middle of a step cannot go on, and its C has no
/// way to say so. The message is all it says, since a record of the log would need memory on this worker. A free block
/// is taken without a lock, and the lock is only for a block that is new, since an arena takes pushes from one thread.
pub const SolverMemory.take := fn(solver: *mut SolverMemory, size_bytes: u64) -> *mut u8 {
    let class := class_of(size_bytes);
    if let .some(freed) := solver.free_pop(class) {
        return freed;
    }
    solver.lock.acquire();
    defer solver.lock.release();
    let .value(blocks) := solver.memory.push_uninitialized(Block, class_blocks(class)) else {
        meta.trap(.memory, "the physics solver ran out of memory; give the world a larger `rewind_bytes`");
    };
    return raw.typed(u8, blocks.start);
};

pub const SolverMemory.give := fn(solver: *mut SolverMemory, freed: *mut u8, size_bytes: u64) {
    let first := meta.address(solver.memory.reservation.bytes.start);
    let address := meta.address(freed);
    if address < first or address - first >= solver.memory.position {
        meta.trap(.memory, "a physics block from before the world's memory was routed was freed into it");
    }
    solver.free_push(class_of(size_bytes), freed);
};

/// The first free block of the class, `.none` when there is none.
const SolverMemory.free_pop := fn(solver: *mut SolverMemory, class: u64) -> ?*mut u8 {
    let head := &solver.free[class];
    let first := meta.address(solver.memory.reservation.bytes.start);
    let mut seen := head.load(.acquire);
    while (seen & FREE_OFFSET_MASK) != 0 limit none {
        let freed := raw.at(first + (seen & FREE_OFFSET_MASK));
        // Another worker may take the block and write in it before the exchange. The count of the head has changed
        // by then, and the exchange fails.
        let next := raw.typed(atomic.Atomic(u64), freed).load(.relaxed) & FREE_OFFSET_MASK;
        let desired := next | ((seen & ~FREE_OFFSET_MASK) +% FREE_COUNT_STEP);
        switch head.compare_exchange_weak(seen, desired, .acquire, .relaxed) {
            case .value(_): {
                return .some(freed);
            };
            case .error(found): {
                seen = found;
            };
        }
    }
    return .none;
};

const SolverMemory.free_push := fn(solver: *mut SolverMemory, class: u64, freed: *mut u8) {
    let head := &solver.free[class];
    let offset := meta.address(freed) - meta.address(solver.memory.reservation.bytes.start);
    let next := raw.typed(atomic.Atomic(u64), freed);
    let mut seen := head.load(.relaxed);
    let mut is_pushed := false;
    while not is_pushed limit none {
        next.store(seen & FREE_OFFSET_MASK, .relaxed);
        let desired := offset | ((seen & ~FREE_OFFSET_MASK) +% FREE_COUNT_STEP);
        switch head.compare_exchange_weak(seen, desired, .release, .relaxed) {
            case .value(_): {
                is_pushed = true;
            };
            case .error(found): {
                seen = found;
            };
        }
    }
};

/// The class of the blocks that hold `size_bytes`, a block being 64 bytes. The first four classes are one to four
/// blocks, and each power of two of blocks after them has four classes, a quarter of it apart, so no block is more than
/// a quarter larger than what it holds.
const class_of := fn(size_bytes: u64) -> u64 {
    let blocks := math.max((size_bytes + 63) / 64, 1);
    if blocks <= 4 {
        return blocks - 1;
    }
    let last := blocks - 1;
    // The power of two of `last`, less 2.
    let mut group: u64 = 0;
    while (last >> (group + 3)) != 0 limit iterations CLASSES_COUNT {
        group += 1;
    }
    return 4 + group * 4 + ((last >> group) & 3);
};

/// How many blocks a block of the class has.
const class_blocks := fn(class: u64) -> u64 {
    if class < 4 {
        return class + 1;
    }
    return (5 + (class - 4) % 4) << ((class - 4) / 4);
};

// WORDS

/// More than any record of a solver's words needs, in address space.
const WORDS_BYTES: u64 = 1 << 20;

/// What both solvers speak through, on any worker: a context that one of them at a time holds by its lock.
pub const Words := struct {
    context: contexts.Context;
    memory: arena.Arena;
    /// Guards the context. A spin lock, since a `thread.Lock` would look for the calling thread's record in it.
    lock: thread.SpinLock;
    /// Stands in for the record of whichever thread speaks. Without one the context would keep the first speaker's for
    /// all that follow, and a worker of a pool would be listed a second time.
    speaker: thread.Record;
};

/// Called by `planar` and `spatial` before `main`, on the main thread. The first makes it for both.
pub const words_begin := fn() -> *mut Words {
    if let .some(words) := context.physics.words {
        return words;
    }
    let .value(made) := words_create() else {
        meta.trap(.out_of_memory, "no memory is left for what the physics solvers say");
    };
    context.physics.words = .some(made);
    return made;
};

const words_create := fn(site: meta.Location = meta.caller()) -> Result(*mut Words, arena.OutOfMemory) {
    let words := context.allocator.push(Words)!;
    words.memory = arena.Arena.create(.{ name = "physics words", capacity_bytes = WORDS_BYTES }, site)!;
    words.context = context.for_thread(.{ allocator = .some(&mut words.memory) });
    words.context.temporary = &mut words.memory;
    words.context.physics = .{ words = .some(words) };
    words.speaker = .{ name = allocation.Name.of("physics solver") };
    words.context.thread.name = "physics solver";
    words.context.thread.record = .some(&words.speaker);
    return words;
};

#program.Shutdown
const words_end := fn() {
    if let .some(words) := context.physics.words {
        words.memory.destroy();
        context.physics.words = .none;
    }
};

/// What a solver prints, as a record of the log.
pub const solver_logged := fn(told: *u8) {
    let .some(words) := context.physics.words else {
        return;
    };
    words.lock.acquire();
    defer words.lock.release();
    log.info("the physics solver says", .{ words = text.from_c(told).or(NOT_TEXT) });
};

/// A solver's own assertion, which only its debug builds carry.
pub const solver_asserted := fn(condition: *u8, file: *u8, line: c_int) {
    if let .some(words) := context.physics.words {
        words.lock.acquire();
        defer words.lock.release();
        log.error(
            "a physics solver's assertion failed",
            .{
                condition = text.from_c(condition).or(NOT_TEXT),
                file = text.from_c(file).or(NOT_TEXT),
                line = s32.(line),
            },
        );
    }
    meta.trap(.assert, "a physics solver's assertion failed");
};

const NOT_TEXT := "text that is not UTF-8";
