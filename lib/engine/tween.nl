//! Moves a value to a target over time: `tween.to(&mut card.position, .{ 40.0, 0.0 }, 0.3, .{ ease = .cubic_out })`. The
//! value is written once a tick until it arrives; what ends before its tweens do ends them with `cancel_in`.
//!
//! These are for what a program shows: they run by its own clock, stand outside its state, and one that is not
//! `is_essential` lands at once under reduced motion, `motion_set`. What the game decides, a door or a lift, moves by a
//! `Course`, a plain value in the state that is saved and rewound with it and that no setting of a person touches.
//!
//! A tween starts from what its value is when its delay is over, and all of them advance in the order they were started,
//! so one follows another without knowing where it ended.
scope tween;

const app := scope "engine/app";
const convert := scope "std/convert";
const ease := scope "engine/tween/ease";
const handle := scope "std/handle";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const shown := scope "engine/shown";

pub const Ease := ease.Ease;

pub const TWEENS_MAX: u64 = 4096;
pub const FOREVER: u32 = u32.maximum;

/// Good in the run that made it, so a save leaves it out.
pub const Tween := handle.Handle(Running);
pub const Tween.IS_OF_ONE_RUN: b8 = true;

/// What a repeated step gets for its tween. Its slot is one no pool has.
const NOT_STARTED: Tween = .{ generation = 1, slot = u32.maximum };

/// What ends when a tween has arrived. The tween is gone by then, so it may start another, and cancel any that arrives in
/// the same tick after it.
pub const Done := fn(arrived: Running);

pub const Options := struct {
    ease: Ease = .quadratic_out;
    delay_seconds: f32 = 0.0;
    /// How often it runs, `FOREVER` until cancelled.
    times: u32 = 1;
    /// Every second run goes back instead of starting over.
    turns_back: b8 = false;
    /// Moves under reduced motion too, for one that says something nothing else does.
    is_essential: b8 = false;
    done: ?Done = .none;
} requires times > 0;

/// Where a tween writes.
pub const Target := union { f32: *mut f32; f32x2: *mut f32x2; f32x3: *mut f32x3; f32x4: *mut f32x4; };

/// One tween as it stands, as `running` lists it.
pub const Running := struct {
    target: Target;
    /// Of no length under reduced motion.
    course: Course(f32x4);
    done: ?Done;
    /// Set once the delay is over and `course.from` was read.
    is_started: b8 = false;
    site: meta.Location;
};

/// What a person's settings ask of everything that moves, `engine/settings`.
pub const Motion := struct {
    /// 0 is reduced motion.
    scale: f32 = 1.0;
    /// How much of its brightness a whole screen may change a second, `.none` for any.
    flash_rate_max: ?f32 = .none;
} requires scale >= 0.0 and flash_rate_max.or(1.0) > 0.0;

const Holder := struct {
    /// The one asked for last.
    asked: Tween;
    /// The one that writes the value, once one has begun to.
    writer: ?Tween = .none;
};

const Holder.is_held := fn(holder: *Holder, pool: *handle.Pool(Running)) -> b8 {
    let is_written := if let .some(writer) := holder.writer { pool.contains(writer) } else { false };
    return is_written or pool.contains(holder.asked);
};

/// So many more holders than tweens are cleared away together.
const HOLDERS_SPARE: u64 = 256;

/// A tween by the address it writes to, which is what `cancel_in` looks for.
const Placed := struct {
    address: u64;
    tween: Tween;
};

#context.Field.{ name = "tweens" }
pub const Tweens := struct {
    pool: ?handle.Pool(Running) = .none;
    /// As they were started, the cancelled among them until the next advance.
    order: list.DynamicArray(Tween) = .{};
    /// By the address of each value that has a tween. Those of tweens that are gone stay until there are too many.
    holders: map.Map(u64, Holder) = .{};
    /// Every tween again, in the order of the address it writes to, so that `cancel_in` finds those in a range by a
    /// search. Those of tweens that are gone stay until there are too many.
    placed: list.DynamicArray(Placed) = .{};
    motion: Motion = .{};
};

const pool_held := fn() -> *mut handle.Pool(Running) {
    let tweens := &mut context.tweens;
    if tweens.pool is .none {
        tweens.pool = .some(handle.Pool(Running).create(.{ memory = .some(context.allocator), name = "tweens" }));
        tweens.order = .create(context.allocator);
        tweens.holders = .create(context.allocator);
        tweens.placed = .create(context.allocator);
    }
    let .some(pool) := &mut tweens.pool else {
        unreachable;
    };
    return pool;
};

/// How many entries of `placed` stand before the first at `address` or past it.
const placed_first := fn(placed: *list.DynamicArray(Placed), address: u64) -> u64 {
    let mut low: u64 = 0;
    let mut high := placed.items.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        if placed.items[middle].address < address {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return low;
};

/// A value has one tween at a time: once this one's delay is over it ends the one that moves the value then, which calls
/// no `done`. Of a vector and one of its parts, each with a tween, nothing is noticed.
///
/// The tween keeps the address of `value` and writes through it every tick until it arrives, so `value` must stay where
/// it is until then: R-187, a raw pointer is for what outlives its holder. A value in a list that grows, a map or a
/// pool that moves its rows is not that, and what holds it ends its tweens first, with `cancel_in`.
///
/// A repeated step, `app.is_running_again`, starts none: a value that no tween holds is at once where this one would
/// end, any other goes on as it does, no `done` is called, and the handle is that of a tween that is gone.
///
/// Refused, with a warning, when `TWEENS_MAX` run.
pub const to := fn(
    value: *mut $T,
    target: T,
    seconds: f32,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Tween, union { full; }) {
    let pool := pool_held();
    let target_place := target_of(value);
    let address := target_place.address();
    if app.is_running_again() {
        let is_held := if let .some(holder) := context.tweens.holders.get_pointer(address) {
            holder.is_held(pool)
        } else {
            false
        };
        // One without an end, or whose last run goes back, leaves the value where it is.
        let ends_at_target := options.times != FOREVER and not (options.turns_back and options.times % 2 == 0);
        if not is_held and ends_at_target {
            target_place.write(widened(target));
        }
        return .value(NOT_STARTED);
    }
    if pool.count >= TWEENS_MAX {
        log.warn("no tween started: too many run", .{ tweens_max = TWEENS_MAX }, site);
        return .error(.full);
    }
    // Read once, so that the setting does not cut short what runs.
    let scale := if options.is_essential { 1.0 } else { context.tweens.motion.scale };
    let inserted := pool.insert(
        .{
            target = target_place,
            course = .{
                from = target_place.read(),
                to = widened(target),
                seconds = math.max(seconds, 0.0) * scale,
                ease = options.ease,
                delay_left = math.max(options.delay_seconds, 0.0),
                times_left = options.times,
                turns_back = options.turns_back,
            },
            done = options.done,
            site,
        },
        site,
    );
    let started := inserted.map_error(fn(_) .full)!;
    if not holder_keep(address, started, site) {
        pool.free(started);
        return .error(.full);
    }
    return .value(started);
};

/// Notes `started` as the last one asked for `address`, in the order of starts, and by its address. Whether all of it fit.
const holder_keep := fn(address: u64, started: Tween, site: meta.Location) -> b8 {
    let tweens := &mut context.tweens;
    // The writer stays as it was, so a held value is looked up once.
    let .value(ensured) := tweens.holders.ensure(address, .{ asked = started }, site) else {
        return false;
    };
    ensured.value.asked = started;
    if tweens.order.push(started) is .error(_) {
        return false;
    }
    let place := placed_first(&tweens.placed, address);
    return tweens.placed.insert(place, .{ address, tween = started }, site) is .value(_);
};

const target_of := fn(value: *mut f32) -> Target { return .f32(value); };
const target_of := fn(value: *mut f32x2) -> Target { return .f32x2(value); };
const target_of := fn(value: *mut f32x3) -> Target { return .f32x3(value); };
const target_of := fn(value: *mut f32x4) -> Target { return .f32x4(value); };

const widened := fn(value: f32) -> f32x4 { return .{ value, 0.0, 0.0, 0.0 }; };
const widened := fn(value: f32x2) -> f32x4 { return .{ value.x, value.y, 0.0, 0.0 }; };
const widened := fn(value: f32x3) -> f32x4 { return .{ value.x, value.y, value.z, 0.0 }; };
const widened := fn(value: f32x4) -> f32x4 { return value; };

const Target.read := fn(target: Target) -> f32x4 {
    return switch target {
        case .f32(value): { widened(*value) };
        case .f32x2(value): { widened(*value) };
        case .f32x3(value): { widened(*value) };
        case .f32x4(value): { *value };
    };
};

const Target.write := fn(target: Target, now: f32x4) {
    switch target {
        case .f32(value): { *value = now.x; };
        case .f32x2(value): { *value = .{ now.x, now.y }; };
        case .f32x3(value): { *value = .{ now.x, now.y, now.z }; };
        case .f32x4(value): { *value = now; };
    }
};

const Target.address := fn(target: Target) -> u64 {
    return switch target {
        case .f32(value): { meta.address(value) };
        case .f32x2(value): { meta.address(value) };
        case .f32x3(value): { meta.address(value) };
        case .f32x4(value): { meta.address(value) };
    };
};

/// Tweens one after another, each step's `delay_seconds` the gap before it:
///
/// ```nya
/// let mut entrance: tween.Sequence = .{};
/// entrance.then(&mut title.position, .{ 0.0, 80.0 }, 0.4)!;
/// entrance.then(&mut title.alpha, 1.0, 0.2, .{ delay_seconds = 0.1 })!;
/// ```
pub const Sequence := struct {
    /// When the next step begins.
    seconds: f32 = 0.0;
};

/// A step that runs `FOREVER` is one nothing can follow.
pub const Sequence.then := fn(
    sequence: *mut Sequence,
    value: *mut $T,
    target: T,
    seconds: f32,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Tween, union { full; })
requires options.times != FOREVER
{
    let mut step := options;
    step.delay_seconds = sequence.seconds + math.max(options.delay_seconds, 0.0);
    let started := to(value, target, seconds, step, site)!;
    sequence.seconds = step.delay_seconds + math.max(seconds, 0.0) * convert.round_nearest(f32, options.times);
    return started;
};

/// Leaves the value where it is and calls no `done`. One that has arrived is no error. This and the two below work in a
/// repeated step too, since what holds the value may go in it; what they end there is not started again.
pub const cancel := fn(tween: Tween) {
    let pool := pool_held();
    if pool.contains(tween) {
        pool.free(tween);
    }
};

/// Every tween that writes into `bytes`, `meta.bytes(&card)`, before what holds them goes. It finds them by a search of
/// the addresses the tweens write to, so it costs what it ends and not what runs.
pub const cancel_in := fn(bytes: Slice(*u8)) -> u64 {
    if bytes.count == 0 {
        return 0;
    }
    let pool := pool_held();
    let placed := &mut context.tweens.placed;
    let first := meta.address(bytes.start);
    let before := pool.count;
    let start := placed_first(placed, first);
    let mut end := start;
    let count := placed.items.count;
    // Past `first`, so the difference is no wrap.
    while end < count and placed.items[end].address - first < bytes.count limit iterations count {
        let tween := placed.items[end].tween;
        if pool.contains(tween) {
            pool.free(tween);
        }
        end += 1;
    }
    placed.remove_range(start .. end);
    return before - pool.count;
};

pub const cancel_all := fn() {
    let pool := pool_held();
    for (tween, _) in pool.walk() {
        pool.free(tween);
    }
    context.tweens.placed.clear();
};

pub const is_running := fn(tween: Tween) -> b8 {
    return pool_held().contains(tween);
};

/// How far along its curve it is: 0 through its delay, 1 once it is gone.
pub const progress := fn(tween: Tween) -> f32 {
    let pool := pool_held();
    if not pool.contains(tween) {
        return 1.0;
    }
    return pool.get(tween).course.level();
};

/// `for (handle, moving) in tween.running() { ... }`, in no order.
pub const running := fn() -> handle.Walk(Running) {
    return pool_held().walk();
};

pub const count := fn() -> u64 {
    return pool_held().count;
};

/// For the tweens started from now on.
pub const motion_set := fn(motion: Motion) {
    context.tweens.motion = motion;
};

/// Makes `tween` the one that writes to `address` and answers which did so far.
const writer_change := fn(pool: *handle.Pool(Running), address: u64, tween: Tween) -> ?Tween {
    let holders := &mut context.tweens.holders;
    let before := if let .some(holder) := holders.get(address) { holder } else { Holder.{ asked = tween } };
    if holders.put(address, .{ asked = before.asked, writer = .some(tween) }) is .error(_) {
        log.error("no memory to know which tween moves a value", .{}, pool.get(tween).site);
    }
    let writer := before.writer?;
    return if pool.contains(writer) { .some(writer) } else { .none };
};

/// Ends the one whose value another tween takes over.
const replace := fn(pool: *mut handle.Pool(Running), tween: Tween, seconds: f32) {
    let moving := pool.get(tween);
    // The steps of a sequence meet at one moment, and rounding may put it a tick early for the second.
    let has_arrived := moving.course.is_last_step(seconds) and moving.advance(seconds);
    let ended := *moving;
    pool.free(tween);
    if not has_arrived {
        log.debug("a tween ends, for another one takes its value", .{}, ended.site);
    } else if let .some(done) := ended.done {
        done(ended);
    }
};

/// Whether the next step begins to write.
const Running.is_starting := fn(moving: *Running, seconds: f32) -> b8 {
    return not moving.is_started and seconds >= moving.course.delay_left;
};

/// Whether it has arrived for good.
const Running.advance := fn(moving: *mut Running, seconds: f32) -> b8 {
    if moving.is_starting(seconds) {
        moving.course.from = moving.target.read();
        moving.is_started = true;
    }
    let moved := moving.course.advance(seconds);
    if moving.is_started {
        moving.target.write(moved.value);
    }
    return moved.has_arrived;
};

#app.System.{ phase = .tick, clock = .program }
const advance := fn(tick: app.Tick) {
    let pool := pool_held();
    let order := &mut context.tweens.order;
    if order.items.count == 0 {
        return;
    }
    @trace("tween.advance") {
        // What a `done` starts has its first step in the next tick.
        let started_count := order.items.count;
        for position in 0 .. started_count {
            let tween := order.items[position];
            // An earlier one's `done` may have cancelled it.
            if not pool.contains(tween) {
                continue;
            }
            let waiting := pool.get(tween);
            if waiting.is_starting(tick.seconds) and
                let .some(earlier) := writer_change(pool, waiting.target.address(), tween) {
                    replace(pool, earlier, tick.seconds);
                    // The other one's `done` may have cancelled it.
                    if not pool.contains(tween) {
                        continue;
                    }
                }
            // Looked up again, for that `done` may have moved the pool's rows.
            let moving := pool.get(tween);
            if not moving.advance(tick.seconds) {
                continue;
            }
            let arrived := *moving;
            pool.free(tween);
            if let .some(done) := arrived.done {
                done(arrived);
            }
        }
        order.retain(fn[pool](tween) pool.contains(*tween));
        if context.tweens.holders.count > pool.count + HOLDERS_SPARE {
            context.tweens.holders.retain(fn[pool](entry) entry.1.is_held(pool));
        }
        if context.tweens.placed.items.count > pool.count + HOLDERS_SPARE {
            context.tweens.placed.retain(fn[pool](entry) pool.contains(entry.tween));
        }
    }
};

// In the last phase, so that everything before may still cancel its own.
#app.System.{ phase = .device_close }
const close := fn() {
    if let .some(pool) := &mut context.tweens.pool {
        for (tween, _) in pool.walk() {
            pool.free(tween);
        }
        pool.destroy();
    }
    // What the tweens hold is gone with the pool; the motion setting stays.
    context.tweens = .{ motion = context.tweens.motion };
};

// A COURSE

/// The way from one value to another as a plain value, for `f32` and vectors of it. The step that owns it advances it:
///
/// ```nya
/// state.door = .{ from = state.door_height, to = OPEN_HEIGHT, seconds = 0.6, ease = .cubic_out };
/// // In a game's tick:
/// let moved := state.door.advance(tick.seconds);
/// state.door_height = moved.value;
/// if moved.has_arrived { door_opened(); }
/// ```
pub const Course := struct(T: type) {
    from: T;
    to: T;
    /// Of one run.
    seconds: f32;
    ease: Ease = .quadratic_out;
    /// Still to wait before the first run.
    delay_left: f32 = 0.0;
    /// How many runs are not over, `FOREVER` for no end.
    times_left: u32 = 1;
    /// Every second run goes back instead of starting over.
    turns_back: b8 = false;
    /// Of the run it is in.
    elapsed: f32 = 0.0;
    is_backwards: b8 = false;
} requires seconds >= 0.0 and math.is_finite(seconds) and delay_left >= 0.0 and math.is_finite(delay_left)
    and elapsed >= 0.0 and math.is_finite(elapsed);

pub const Moved := struct(T: type) {
    value: T;
    /// True in the one tick in which the last run ended.
    has_arrived: b8;
};

pub const Course.advance := fn(course: *mut Course($T), seconds: f32) -> Moved(T)
requires seconds >= 0.0 and math.is_finite(seconds)
{
    if course.is_over() {
        return .{ value = course.value(), has_arrived = false };
    }
    let left := seconds - course.delay_left;
    course.delay_left = math.max(-left, 0.0);
    if left < 0.0 {
        return .{ value = course.value(), has_arrived = false };
    }
    if course.seconds == 0.0 and course.times_left == FOREVER {
        // What never ends does not arrive: it rests at `from`, where a thing that blinks is still to be seen.
        return .{ value = course.value(), has_arrived = false };
    }
    if course.seconds == 0.0 {
        // No time at all is the end of the last run.
        course.is_backwards = course.turns_back and course.times_left % 2 == 0;
        course.times_left = 0;
        return .{ value = course.value(), has_arrived = true };
    }
    // The rest of a tick in which the delay ended is already the run's.
    course.elapsed += left;
    let is_run_over := course.elapsed >= course.seconds;
    if is_run_over and course.times_left != FOREVER {
        course.times_left -= 1;
    }
    if is_run_over and course.times_left > 0 {
        // What a run took too long is the next one's, or a loop would lose a little time each round. A tick longer than
        // the run itself makes no more than one of it.
        course.elapsed = math.min(course.elapsed - course.seconds, course.seconds);
        course.is_backwards = course.is_backwards != course.turns_back;
    }
    return .{ value = course.value(), has_arrived = course.is_over() };
};

/// Where it stands now. At its end this is `to` itself, or `from` where the last run went back.
pub const Course.value := fn(course: *Course($T)) -> T {
    let level := course.level();
    // The sum in `lerp` rounds, and often misses `to` by a bit.
    return if level == 1.0 { course.to } else { math.lerp(course.from, course.to, level) };
};

/// How far along its curve it is, 0 at `from` and 1 at `to`. `back` and `elastic` pass both on the way.
pub const Course.level := fn(course: *Course($T)) -> f32 {
    if course.seconds == 0.0 {
        return if course.is_over() and not course.is_backwards { 1.0 } else { 0.0 };
    }
    let share := math.min(course.elapsed / course.seconds, 1.0);
    return course.ease.at(if course.is_backwards { 1.0 - share } else { share });
};

/// Whether `seconds` more bring it to its end.
const Course.is_last_step := fn(course: *Course($T), seconds: f32) -> b8 {
    return course.times_left == 1 and course.elapsed + seconds >= course.seconds + course.delay_left;
};

/// Whether it has arrived for good.
pub const Course.is_over := fn(course: *Course($T)) -> b8 {
    return course.times_left == 0;
};

const COURSE_ELAPSED: u64 = 0;
const COURSE_DELAY: u64 = 1;
const COURSE_TIMES: u64 = 2;
const COURSE_WAITING: u64 = 0;
const COURSE_MOVING: u64 = 1;
const COURSE_ARRIVED: u64 = 2;

pub const Course.KIND: live.Kind = .{
    name = "tween course",
    numbers = .{
        .{ name = "into this run", unit = .nanoseconds, bound = .overwrites },
        .{ name = "delay left", unit = .nanoseconds },
        // 4294967295 is `FOREVER`.
        .{ name = "runs left" },
    },
    states = .{ "waiting", "moving", "arrived" },
};

pub const Course.show := fn(course: *Course($T), object: live.Object) {
    context.live.capacity_set(object, COURSE_ELAPSED, shown.nanoseconds(course.seconds));
    context.live.set(object, COURSE_ELAPSED, shown.nanoseconds(math.min(course.elapsed, course.seconds)));
    context.live.set(object, COURSE_DELAY, shown.nanoseconds(course.delay_left));
    context.live.set(object, COURSE_TIMES, course.times_left);
    context.live.state_set(
        object,
        if course.is_over() { COURSE_ARRIVED } else if course.delay_left > 0.0 { COURSE_WAITING } else { COURSE_MOVING },
    );
};
