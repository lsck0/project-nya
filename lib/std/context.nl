//! What every function sees as `context`, R-200: the calling thread's arenas, observers and random numbers, and the
//! effect tables through which the program touches the world, R-224. A library adds a field of its own by tagging a
//! struct `#context.Field.{ name = "ui" }`, and the program one for itself with `#context.State`.
//!
//! ```nya
//! with context.files = &mut recorded { settings_load()!; }
//!
//! let worker := thread.start(.{ name = "sum", context = context.for_thread(.{}) }, sum_up)!;
//! ```
scope context;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const clock := scope "std/clock";
const crash := scope "std/crash";
const entropy := scope "std/entropy";
const environment := scope "std/environment";
const file := scope "std/file";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const net := scope "std/net";
const platform := scope "std/platform";
const process := scope "std/process";
const profile := scope "std/profile";
const random := scope "std/random";
const terminal := scope "std/terminal";
const thread := scope "std/thread";

/// Makes the tagged struct a field of every thread's context, which starts from the struct's defaults.
pub const Field := struct {
    name: String;
};

pub const Field.check := fn(field: *Field, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let mut count: u64 = 0;
    for known in meta.fields(Context) {
        count += if known.name == field.name { 1 } else { 0 };
    }
    return if count > 1 {
        meta.refused(target.span, f"the context has a field `{field.name}` already")
    } else {
        .{}
    };
};

/// Marks the one struct a program carries in `context.state`. A thread gets one of its own from whoever starts it, so
/// what several threads write stands in a `thread.Mutex` inside it.
pub const State := struct {};

pub const State.check := fn(_: *State, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    return if meta.tagged(State).count > 1 {
        meta.refused(target.span, "a program has one `#context.State`")
    } else {
        .{}
    };
};

/// The observers a new thread starts with. The program's stand in one record that all its threads share, so an exporter
/// for all of them goes there before they start, `context.defaults.logger = history.logger();`, where a `with` on
/// `context.logger` changes its own thread alone. A test puts a record of its own in place.
pub const Defaults := struct {
    logger: *mut log.Logger;
    profiler: *mut profile.Profiler;
};

/// Everything but what libraries add. The compiler lays the tagged fields out behind these.
@lang(.context)
pub const Context := struct {
    /// What the program was started with.
    environment: *environment.Environment;

    /// What lives as long as the program, or as the thread.
    allocator: *mut arena.Arena;
    /// What lives as long as a frame or a request, whose loop resets it.
    temporary: *mut arena.Arena;

    logger: *mut log.Logger;
    profiler: *mut profile.Profiler;
    defaults: *mut Defaults;
    /// What is open in the program, with its numbers.
    live: *mut live.Registry;
    /// Who holds how much memory.
    allocations: *allocation.Ledger;
    crashing: *mut crash.State;

    /// Of the seed the program started with, so a run repeats with it. Every thread has its own.
    random: random.Generator;
    /// Under which `std/map` and `std/set` hash their keys. Drawn from the system's entropy once for the whole process,
    /// and `hash.KEY_FIXED` in a simulation and in a test. Never show it: whoever knows it can choose keys that all
    /// collide.
    hash_key: (u64, u64);

    files: *mut file.Table;
    network: *mut net.Network;
    clock: *mut clock.Table;
    entropy: *mut entropy.Table;
    input: *mut terminal.Input;
    output: *mut terminal.Output;
    threads: *mut thread.Table;
    processes: *mut process.Table;
    platform: *mut platform.Table;
    allocating: *mut allocation.Table;
};

pub const ThreadOptions := struct {
    /// An arena of the thread's own without one, which whoever joins the thread takes over. An arena takes pushes from
    /// one thread at a time, so naming one says that no other pushes there until the join.
    allocator: ?*mut arena.Arena = .none;
    /// The program's without one, as the profiler.
    logger: ?*mut log.Logger = .none;
    profiler: ?*mut profile.Profiler = .none;
};

/// The context of a new thread: the effect tables and registries as they stand here, so what is simulated stays so, the
/// program's logger and profiler, and each other field from its defaults. `thread.start` gives it the arenas and what
/// else belongs to the one thread, so a pool may start each of its workers from a copy. Until then it holds the arenas
/// of this thread, which another must not use.
pub const Context.for_thread := fn(parent: *Context, options: ThreadOptions) -> Context {
    let mut made: Context = .{
        environment = parent.environment,
        allocator = options.allocator.or(parent.allocator),
        temporary = parent.temporary,
        logger = options.logger.or(parent.defaults.logger),
        profiler = options.profiler.or(parent.defaults.profiler),
        defaults = parent.defaults,
        live = parent.live,
        allocations = parent.allocations,
        crashing = parent.crashing,
        random = parent.random,
        hash_key = parent.hash_key,
        files = parent.files,
        network = parent.network,
        clock = parent.clock,
        entropy = parent.entropy,
        input = parent.input,
        output = parent.output,
        threads = parent.threads,
        processes = parent.processes,
        platform = parent.platform,
        allocating = parent.allocating,
    };
    made.thread.needs_allocator = options.allocator is .none;
    return made;
};

/// `for_thread` in a program with a `#context.State`, which the new thread gets as a value: `context.for_thread(.{},
/// State.{ rooms })`.
pub const Context.for_thread := fn(parent: *Context, options: ThreadOptions, state: $S) -> Context
requires S: Sendable and meta.tag_find(S, State) is .some(_)
{
    let mut made := parent.for_thread(options);
    made.state = state;
    return made;
};

/// Makes the context the one of thread `index`, `allocator` its own arena where `for_thread` was given none. Its random
/// numbers follow from the parent's seed and the index alone, so they do not change with the order in which threads
/// start.
pub const Context.begin := fn(
    begun: *mut Context,
    allocator: ?*mut arena.Arena,
    temporary: *mut arena.Arena,
    index: u32,
    name: String,
) {
    begun.allocator = allocator.or(begun.allocator);
    begun.temporary = temporary;
    begun.random = begun.random.child(index);
    begun.thread.needs_allocator = false;
    begun.thread.index = index;
    begun.thread.name = name;
};

/// The arena behind `context.temporary`. Address space alone: a page is taken once something is written there.
pub const TEMPORARY: arena.Options = .{ name = "temporary", capacity_bytes = 1073741824, is_one_thread = true };
