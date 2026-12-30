//! Cutscenes: tracks of timed cues, each cue the game's own union, played in one order, held where the player must act,
//! and skipped without losing what they change.
//!
//! ```nya
//! const Cue := union { camera: String; say: Line; sound: String; };
//! const INTRO := story.Timeline(Cue).from(meta.arena(), .{ name = "intro", tracks = .{
//!     .{ name = "camera", cues = .{ .{ at = 0.0, does = .cue(.camera("wide")) } } },
//!     .{ name = "voice", cues = .{ .{ at = 1.5, does = .cue(.say(.{ ... })) }, .{ at = 4.0, does = .wait } } },
//! } })!;
//! let mut reel := INTRO.play();
//! INTRO.tick(&mut reel, seconds, fn[stage](cue, is_skipped) stage.play(cue, is_skipped));
//! ```
scope timeline;

const .{ arena, convert, error, hash, io, live, log, math, meta, text } := scope "std";
const shown := scope "engine/shown";
const value := scope "engine/world/value";

pub const SECONDS_MAX: f32 = 600.0;

/// How many cues may stand at the time of a wait and before it.
pub const HERE_MAX: u64 = 16;

pub const Does := union(Cue: type) {
    @implicit cue: Cue;
    /// Holds the timeline here until `Timeline.proceed`.
    wait;
};

pub const Timed := struct(Cue: type) {
    at: f32;
    does: Does(Cue);
} requires at >= 0 and at <= SECONDS_MAX;

pub const Track := struct(Cue: type) {
    name: String;
    cues: Slice(*Timed(Cue));
};

/// As it is written.
pub const Score := struct(Cue: type) {
    name: String;
    tracks: Slice(*Track(Cue));
    /// At least until the last cue.
    seconds: f32 = 0.0;
} requires seconds >= 0 and seconds <= SECONDS_MAX;

pub const Placed := struct(Cue: type) {
    at: f32;
    does: Does(Cue);
    track: u32;
    /// By which a reel knows it again after an edit: 32 bits of a hash of its track's name and of whether it waits, and
    /// below them 32 of what it does.
    own: u64;
    /// The hashes of this one and of all before it, summed, so two cues that change places leave it as it is.
    behind: u64;
};

/// As it is played, every track's cues in one order.
pub const Timeline := struct(Cue: type) {
    name: String;
    tracks: Slice(*Track(Cue));
    cues: Slice(*Placed(Cue));
    seconds: f32;
};

pub const TimelineProblem := union {
    no_tracks;
    empty_track: String;
    track_twice: String;
    /// A track waits twice at one time, so a saved reel could not tell at which it stands.
    wait_twice: String;
    /// More than `HERE_MAX` cues stand at the time of this track's wait and before it, more than a reel remembers.
    wait_crowded: String;
    out_of_memory;
};

pub const TimelineProblem.format := fn(
    problem: *TimelineProblem,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *problem {
        case .no_tracks: { out.write("a timeline needs a track")!; };
        case .empty_track(name): { out.write(f"the track `{name}` has no cues")!; };
        case .track_twice(name): { out.write(f"two tracks are called `{name}`")!; };
        case .wait_twice(name): { out.write(f"the track `{name}` waits twice at one time")!; };
        case .wait_crowded(name): {
            out.write(f"with the wait of the track `{name}` more than {HERE_MAX} cues stand at one time")!;
        };
        case .out_of_memory: { out.write("there is no memory for the timeline")!; };
    }
};

/// Merges the tracks. Cues of one time keep the order they are written in, track by track.
pub const Timeline.from := fn(memory: *mut arena.Arena, score: Score($Cue)) -> Result(Timeline(Cue), TimelineProblem) {
    if score.tracks.count == 0 {
        return .error(.no_tracks);
    }
    let mut count: u64 = 0;
    for index in 0 .. score.tracks.count {
        let track := &score.tracks[index];
        if track.cues.count == 0 {
            return .error(.empty_track(track.name));
        }
        for earlier in score.tracks[0 .. index] {
            if earlier.name == track.name {
                return .error(.track_twice(track.name));
            }
        }
        for position in 0 .. track.cues.count {
            for earlier in track.cues[0 .. position] {
                let timed := &track.cues[position];
                if timed.does is .wait and earlier.does is .wait and earlier.at == timed.at {
                    return .error(.wait_twice(track.name));
                }
            }
        }
        count += track.cues.count;
    }

    let cues := memory.push_uninitialized(Placed(Cue), count)!;
    let mut placed: u64 = 0;
    for index in 0 .. score.tracks.count {
        for timed in score.tracks[index].cues {
            let mut slot := placed;
            while slot > 0 and cues[slot - 1].at > timed.at limit none {
                cues[slot] = cues[slot - 1];
                slot -= 1;
            }
            cues[slot] = .{
                at = timed.at,
                does = timed.does,
                track = convert.exact(u32, index),
                own = own_hash(score.tracks[index].name, timed),
                behind = 0,
            };
            placed += 1;
        }
    }
    let mut behind: u64 = 0;
    let mut here: u64 = 0;
    for position in 0 .. cues.count {
        let cue := &mut cues[position];
        behind = behind +% cue.own;
        cue.behind = behind;
        here = if position > 0 and cues[position - 1].at == cue.at { here + 1 } else { 1 };
        if cue.does is .wait and here > HERE_MAX {
            return .error(.wait_crowded(score.tracks[cue.track].name));
        }
    }
    return .value(
        .{ name = score.name, tracks = score.tracks, cues, seconds = math.max(score.seconds, cues[count - 1].at) },
    );
};

/// A cue that holds more than plain values, a function or a slice, goes by its time instead of by what it does.
const own_hash := fn(track: String, timed: *Timed($Cue)) -> u64 {
    let mut place := hash.Hasher.create(if timed.does is .wait { 0 } else { 1 });
    place.write(track.bytes());
    let mut content := hash.Hasher.create(0);
    if let .cue(cue) := timed.does {
        if value.is_plain_in_run(Cue) {
            value.digest(&mut content, &cue);
        } else {
            value.digest(&mut content, &timed.at);
        }
    }
    return (place.finish() & TRACK_BITS) | (content.finish() >> 32);
};

const TRACK_BITS: u64 = 0xFFFF_FFFF_0000_0000;

const PLAYED: u64 = 0;
const SKIPPED: u64 = 1;
const AT: u64 = 2;
const PLAYING: u64 = 0;
const WAITING: u64 = 1;
const OVER: u64 = 2;

/// Which cues are behind a reel, so that after an edit of the timeline it knows them again. It holds hashes and no
/// names, so it keeps nothing of the timeline alive.
pub const ReelMark := struct {
    /// All of them, `Placed.behind` of the last.
    behind: u64 = 0;
    /// Whether that is every cue at the reel's own time. It is not before the first tick, nor at a wait that others
    /// follow at the same time.
    is_time_done: b8 = false;
    /// Those at a wait's own time up to the wait, `Placed.own` of each and the wait's last. Empty but at a wait.
    here: u64[HERE_MAX] = meta.zero(u64[HERE_MAX]);
    here_count: u32 = 0;
} requires here_count <= HERE_MAX;

/// Where one showing stands, plain values for a saved game.
pub const Reel := struct {
    seconds: f32 = 0.0;
    /// How many cues were handed over, and how many of them by a skip.
    next: u32 = 0;
    skipped: u32 = 0;
    is_waiting: b8 = false;
    mark: ReelMark = .{};
    /// Whether it had come to its end when it last moved. `Timeline.is_over` knows, also after the timeline changed.
    has_ended: b8 = false;
} requires seconds >= 0;

pub const Reel.KIND: live.Kind = .{
    name = "story timeline",
    numbers = .{ .{ name = "cues" }, .{ name = "cues skipped" }, .{ name = "time", unit = .nanoseconds } },
    states = .{ "playing", "waiting for the player", "over" },
};

pub const Reel.show := fn(reel: *Reel, object: live.Object) {
    context.live.state_set(object, if reel.is_waiting { WAITING } else if reel.has_ended { OVER } else { PLAYING });
    context.live.set(object, PLAYED, reel.next);
    context.live.set(object, SKIPPED, reel.skipped);
    context.live.set(object, AT, shown.nanoseconds(f64.(reel.seconds)));
};

pub const Timeline.play := fn(timeline: *Timeline($Cue)) -> Reel {
    log.debug("a timeline starts", .{ timeline = timeline.name });
    return .{};
};

/// What an edit of the timeline, or a damaged save, did to a reel. Its time stays. A cue that now stands before that
/// time and was not handed over never is, and one that was and now stands after it is handed over again. At the time of
/// a wait the reel knows a cue by its track's name and what it does. One it does not find again it takes for the first
/// on the same track that is new to it, since a cue whose text was edited looks like that. Any other is a new one. Only
/// where one edit takes the wait away, changes a cue and puts a new one before it on its track is the changed one
/// played again.
pub const ReelMisfit := enum u8 {
    /// It was past the end, and stands at the end now, with every cue behind it.
    past_end;
    /// The cues behind it are others now, or its own numbers contradict each other.
    cues_moved;
    /// The wait it stood at is no longer at that time, so it goes on with what came after the wait.
    wait_gone;
    /// At the time of its wait a cue now stands before one it has handed over, and is a new one or one that was still
    /// to come. Which of the two cannot be told, and it is not handed over.
    cue_passed;
};

pub const ReelResumed := struct {
    reel: Reel;
    /// `.none` where everything was kept.
    misfit: ?ReelMisfit;
};

/// Goes on from a save. `ReelMisfit` says what an edit since then does to it.
pub const Timeline.resume := fn(timeline: *Timeline($Cue), saved: Reel) -> ReelResumed {
    let mut reel := saved;
    let misfit := timeline.reel_fit(&mut reel);
    if misfit is .none {
        log.info("a timeline goes on", .{ timeline = timeline.name, at = saved.seconds, next = saved.next });
    }
    reel.has_ended = timeline.is_over(&reel);
    return .{ reel, misfit };
};

/// Moves on and hands each cue that is due to `play` once, `is_skipped` false.
pub const Timeline.tick := fn(
    timeline: *Timeline($Cue),
    reel: *mut Reel,
    seconds: f32,
    $play: fn(cue: *Cue, is_skipped: b8),
)
requires seconds >= 0
{
    @trace("story.timeline.tick") {
        // A hot reload may have changed the cues.
        _ = timeline.reel_fit(reel);
        reel.has_ended = timeline.is_over(reel);
        if reel.is_waiting or reel.has_ended {
            return;
        }
        // Every cue is at the end or before it, so one long step still reaches the last.
        reel.seconds = math.min(reel.seconds + seconds, timeline.seconds);
        while reel.next < timeline.cues.count and timeline.cues[reel.next].at <= reel.seconds limit none {
            let placed := &timeline.cues[reel.next];
            reel.next += 1;
            switch placed.does {
                case .cue(cue): { play(&cue, false); };
                case .wait: {
                    // At the wait's own time, so what follows keeps its distance however long the player takes.
                    reel.is_waiting = true;
                    reel.seconds = placed.at;
                    log.debug(
                        "a timeline waits for the player",
                        .{ timeline = timeline.name, track = timeline.tracks[placed.track].name, at = placed.at },
                    );
                    break;
                };
            }
        }
        reel.mark = timeline.mark_of(reel);
        if reel.is_waiting {
            timeline.wait_mark(reel);
        }
        reel.has_ended = timeline.is_over(reel);
        if reel.has_ended {
            log.debug("a timeline is over", .{ timeline = timeline.name });
        }
    }
};

/// Lets a waiting showing go on.
pub const Timeline.proceed := fn(timeline: *Timeline($Cue), reel: *mut Reel) {
    if not reel.is_waiting {
        return;
    }
    reel.is_waiting = false;
    reel.has_ended = timeline.is_over(reel);
    log.debug("a timeline goes on after its wait", .{ timeline = timeline.name, at = reel.seconds });
};

/// Ends the showing, and hands over the rest with `is_skipped` true, so what a cue changes for good still happens.
pub const Timeline.skip := fn(timeline: *Timeline($Cue), reel: *mut Reel, $play: fn(cue: *Cue, is_skipped: b8)) {
    @trace("story.timeline.skip") {
        _ = timeline.reel_fit(reel);
        let from := *reel;
        for placed in timeline.cues[from.next .. timeline.cues.count] {
            if let .cue(cue) := placed.does {
                play(&cue, true);
            }
        }
        let next := convert.exact(u32, timeline.cues.count);
        let skipped := next - from.next;
        *reel = .{
            seconds = timeline.seconds,
            next,
            // No more than `next`, since `reel_fit` held what was there to what was handed over.
            skipped = from.skipped + skipped,
            has_ended = true,
        };
        reel.mark = timeline.mark_of(reel);
        log.debug("a timeline was skipped", .{ timeline = timeline.name, at = from.seconds, cues = skipped });
    }
};

pub const Timeline.is_over := fn(timeline: *Timeline($Cue), reel: *Reel) -> b8 {
    return not reel.is_waiting and reel.next >= timeline.cues.count and reel.seconds >= timeline.seconds;
};

/// What comes next in a showing and when.
pub const Awaited := union(Cue: type) {
    /// `Timeline.proceed`, at the wait of this track.
    player: struct { track: String; at: f32; };
    /// A cue, or a wait, this many seconds from now.
    cue: struct { track: String; seconds: f32; does: *Does(Cue); };
    /// Every cue is out and the last seconds run.
    end: f32;
    nothing;
};

pub const Awaited.format := fn(
    awaited: *Awaited($Cue),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *awaited {
        case .player(wait): { out.write(f"waits for the player at {wait.at:.2} s, on the track `{wait.track}`")!; };
        case .cue(next): { out.write(f"waits {next.seconds:.2} s for the next cue, on the track `{next.track}`")!; };
        case .end(seconds): { out.write(f"waits {seconds:.2} s for its end")!; };
        case .nothing: { out.write("is over")!; };
    }
};

pub const Timeline.awaits := fn(timeline: *Timeline($Cue), reel: *Reel) -> Awaited(Cue) {
    if reel.is_waiting and let .some(index) := timeline.wait_find(reel) {
        let placed := &timeline.cues[index];
        return .player(.{ track = timeline.tracks[placed.track].name, at = placed.at });
    }
    if reel.next < timeline.cues.count {
        let placed := &timeline.cues[reel.next];
        return .cue(
            .{
                track = timeline.tracks[placed.track].name,
                seconds = math.max(placed.at - reel.seconds, 0.0),
                does = &placed.does,
            },
        );
    }
    return if reel.seconds < timeline.seconds { .end(timeline.seconds - reel.seconds) } else { .nothing };
};

/// The mark of a reel whose `next` and `seconds` are right, without the cues at a wait.
const Timeline.mark_of := fn(timeline: *Timeline($Cue), reel: *Reel) -> ReelMark
requires reel.next <= timeline.cues.count
{
    let cues := timeline.cues;
    let next := reel.next;
    return .{
        behind = if next > 0 { cues[next - 1].behind } else { 0 },
        is_time_done = next == cues.count or cues[next].at != reel.seconds,
    };
};

/// Notes the cues at a wait up to the wait itself, the last one handed over. `Timeline.from` refused a wait with more
/// than there is room for.
const Timeline.wait_mark := fn(timeline: *Timeline($Cue), reel: *mut Reel) {
    let cues := timeline.cues;
    let mut first := reel.next;
    while first > 0 and cues[first - 1].at == reel.seconds limit iterations HERE_MAX {
        first -= 1;
    }
    for cue in cues[first .. reel.next] {
        reel.mark.here[reel.mark.here_count] = cue.own;
        reel.mark.here_count += 1;
    }
};

/// Among the cues behind a waiting reel the wait it stands at.
const Timeline.wait_find := fn(timeline: *Timeline($Cue), reel: *Reel) -> ?u32 {
    if reel.mark.here_count == 0 or reel.next > timeline.cues.count {
        return .none;
    }
    let wait := reel.mark.here[reel.mark.here_count - 1];
    let mut index := reel.next;
    while index > 0 and timeline.cues[index - 1].at == reel.seconds limit none {
        index -= 1;
        if timeline.cues[index].does is .wait and timeline.cues[index].own == wait {
            return .some(index);
        }
    }
    return .none;
};

/// Whether exactly the cues it has handed over are behind the reel, in whatever order.
const Timeline.is_fitting := fn(timeline: *Timeline($Cue), reel: *Reel) -> b8 {
    let cues := timeline.cues;
    let next := reel.next;
    if reel.seconds > timeline.seconds or next > cues.count or reel.skipped > next {
        return false;
    }
    if next > 0 and (cues[next - 1].at > reel.seconds or cues[next - 1].behind != reel.mark.behind) {
        return false;
    }
    if next == 0 and reel.mark.behind != 0 {
        return false;
    }
    if next < cues.count {
        let at := cues[next].at;
        if at < reel.seconds or (at == reel.seconds and reel.mark.is_time_done) {
            return false;
        }
    }
    return not reel.is_waiting or timeline.wait_find(reel) is .some(_);
};

/// Puts a reel from a save, or from before a hot reload, in its place among cues that may have moved, and logs what
/// did not fit.
const Timeline.reel_fit := fn(timeline: *Timeline($Cue), reel: *mut Reel) -> ?ReelMisfit {
    if timeline.is_fitting(reel) {
        return .none;
    }
    let before := *reel;
    let mut misfit: ReelMisfit = .cues_moved;
    if before.seconds > timeline.seconds {
        misfit = .past_end;
        reel.seconds = timeline.seconds;
        reel.next = convert.exact(u32, timeline.cues.count);
        reel.is_waiting = false;
    } else {
        let place := timeline.place_of(&before);
        reel.next = place.next;
        reel.is_waiting = place.is_at_wait;
        if place.passes_cue {
            misfit = .cue_passed;
        } else if before.is_waiting and not reel.is_waiting {
            misfit = .wait_gone;
        }
    }
    reel.skipped = math.min(before.skipped, reel.next);
    // What it handed over at its time stays what it was, whatever now stands between, and the wait the last of it.
    let placed := timeline.mark_of(reel);
    reel.mark.behind = placed.behind;
    reel.mark.is_time_done = placed.is_time_done;
    log.warn("a timeline's reel no longer fits", .{ timeline = timeline.name, misfit, before, after = *reel });
    return .some(misfit);
};

const Place := struct {
    /// How many cues are behind it.
    next: u32;
    is_at_wait: b8 = false;
    /// Whether one of them stood at its time and was not handed over.
    passes_cue: b8 = false;
};

/// Where a reel stands among the cues as they are now. Every cue before its time is behind it and every one after is
/// not. At the time itself it stands after the last cue that its mark knows, or after all when it was through with
/// them.
const Timeline.place_of := fn(timeline: *Timeline($Cue), reel: *Reel) -> Place {
    let cues := timeline.cues;
    let mut first: u32 = 0;
    while first < cues.count and cues[first].at < reel.seconds limit none {
        first += 1;
    }
    let mut end := first;
    while end < cues.count and cues[end].at == reel.seconds limit none {
        end += 1;
    }

    let known := &reel.mark;
    let mut found: Found = .{};
    for position in 0 .. known.here_count {
        found.at[position] = found.cue_like(cues, first .. end, known.here[position], u64.maximum);
    }
    // Then those that only share the track. What stands behind the wait is still to come, so none of it is an old one.
    let mut old_end := end;
    if known.here_count > 0 and let .some(wait) := found.at[known.here_count - 1] {
        old_end = wait;
    }
    for position in 0 .. known.here_count {
        if found.at[position] is .none {
            found.at[position] = found.cue_like(cues, first .. old_end, known.here[position], TRACK_BITS);
        }
    }

    let mut place: Place = .{ next = first };
    let mut met: u32 = 0;
    for position in 0 .. known.here_count {
        if let .some(index) := found.at[position] {
            met += 1;
            place.next = math.max(place.next, index + 1);
            let is_last := position + 1 == known.here_count;
            place.is_at_wait = reel.is_waiting and is_last and cues[index].does is .wait;
        }
    }
    if known.is_time_done {
        place.next = end;
    }
    place.passes_cue = place.next - first > met;
    return place;
};

/// By the place in a mark the cue that is that one now.
const Found := struct {
    at: (?u32)[HERE_MAX] = .{};
};

/// The first cue in `range` that no other place has and whose `own` is alike in `bits`.
const Found.cue_like := fn(found: *Found, cues: Slice(*Placed($Cue)), range: Range(u32), own: u64, bits: u64) -> ?u32 {
    for index in range {
        let mut is_taken := false;
        for other in found.at[..] {
            is_taken = is_taken or *other == .some(index);
        }
        if not is_taken and (cues[index].own & bits) == (own & bits) {
            return .some(index);
        }
    }
    return .none;
};
