//! Walking every branch of a story. From a state it takes each move there is, each on its own copy, until no state is
//! new, so a test learns what no player can reach and where a player gets stuck, with the shortest way there.
//!
//! ```nya
//! #test
//! const every_talk_ends := fn() {
//!     let smith := SMITH.explore(context.temporary, Tale.{ gold = 10 }, .{})!;
//!     assert smith.walk.is_complete and smith.found.stuck.count == 0;
//! };
//! ```
scope explore;

const .{ arena, convert, hash, list, log, map, math } := scope "std";

/// The states a walk's lists have room for before it meets the first of them.
const ROOM_FIRST: u64 = 4096;

pub const ExploreOptions := struct {
    /// Past it the walk stops and says it is not complete. In states and not in time, so it stops alike everywhere. The
    /// walk keeps every state once, so this many times the size of one is about what it takes.
    states_max: u32 = 65_536;
} requires states_max > 0;

/// One state met and how: `move` from the state before it. The start is its own `from`.
pub const Visit := struct(S: type, Move: type) {
    state: S;
    from: u32;
    move: ?Move;
    /// Moves from the start.
    depth: u32;
};

pub const Explored := struct(S: type, Move: type) {
    /// In the order they were met, so the first with some property is a nearest one.
    visits: Slice(*Visit(S, Move));
    /// The states no move leads out of, by their place in `visits`.
    ends: Slice(*u32);
    /// Whether every state that can be reached was.
    is_complete: b8;
};

/// The state met last with one hash, and those met before it with the same.
const Met := struct {
    last: map.Map(u64, u32);
    /// For each visit the one before it with its hash.
    earlier: list.DynamicArray(?u32);
};

const Met.has := fn(met: *Met, visits: Slice(*Visit($S, $Move)), print: u64, state: *S) -> b8 {
    let mut at := met.last.get(print);
    while let .some(visit) := at limit none {
        if visits[visit].state == *state {
            return true;
        }
        at = *met.earlier[visit];
    }
    return false;
};

const Met.add := fn(met: *mut Met, print: u64, visit: u32) -> Result(void, arena.OutOfMemory) {
    _ = met.earlier.push(met.last.get(print))!;
    met.last.put(print, visit)!;
};

/// Every state reached from `start`. `moves` appends what can be done in a state, and `take` does one of them.
pub const explore := fn(
    memory: *mut arena.Arena,
    start: $S,
    options: ExploreOptions,
    $moves: fn(state: *S, moves: *mut list.DynamicArray($Move)) -> Result(void, arena.OutOfMemory),
    $take: fn(state: *mut S, move: *Move) -> Result(void, arena.OutOfMemory),
) -> Result(Explored(S, Move), arena.OutOfMemory)
requires S: Hashable + Equatable
{
    @trace("story.explore") {
        let mut visits := list.DynamicArray(Visit(S, Move)).create(memory);
        let mut ends := list.DynamicArray(u32).create(memory);
        // By hash and place, so no state is kept twice.
        let mut met: Met = .{
            last = map.Map(u64, u32).create(memory),
            earlier = list.DynamicArray(?u32).create(memory),
        };
        let mut open := list.DynamicArray(Move).create(memory);
        // Most walks meet a few thousand states, so the lists begin with room for that and grow only for a larger one.
        let room := math.min(u64.(options.states_max), ROOM_FIRST);
        visits.reserve(room)!;
        met.earlier.reserve(room)!;
        met.last.reserve(room)!;
        _ = visits.push(.{ state = start, from = 0, move = .none, depth = 0 })!;
        met.add(hash.of(start), 0)!;

        let mut is_complete := true;
        let mut position: u32 = 0;
        while position < visits.items.count limit none {
            open.clear();
            moves(&visits.items[position].state, &mut open)!;
            if open.items.count == 0 {
                _ = ends.push(position)!;
            }
            for move in open.items {
                let mut next := visits.items[position].state;
                take(&mut next, move)!;
                let print := hash.of(next);
                if met.has(visits.items, print, &next) {
                    continue;
                }
                if visits.items.count == options.states_max {
                    is_complete = false;
                    break;
                }
                met.add(print, convert.exact(u32, visits.items.count))!;
                let depth := visits.items[position].depth + 1;
                _ = visits.push(.{ state = next, from = position, move = .some(*move), depth })!;
            }
            position += 1;
        }
        log.info("every branch was walked", .{ states = visits.items.count, ends = ends.items.count, is_complete });
        return .value(.{ visits = visits.items, ends = ends.items, is_complete });
    }
};

/// The moves from the start to a state.
pub const Explored.way := fn(
    explored: *Explored($S, $Move),
    memory: *mut arena.Arena,
    visit: u32,
) -> Result(Slice(*Move), arena.OutOfMemory) {
    let depth := explored.visits[visit].depth;
    let way := memory.push_uninitialized(Move, depth)!;
    let mut at := visit;
    for back in 0 .. depth {
        let .some(move) := explored.visits[at].move else {
            // Only the start has no move, and its depth is 0.
            unreachable;
        };
        way[depth - 1 - back] = move;
        at = explored.visits[at].from;
    }
    return .value(way);
};
