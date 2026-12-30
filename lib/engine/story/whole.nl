//! Walking the quests and the dialogues of a game together, over one state. A quest that a dialogue unlocks and a line
//! that a quest opens are found only here, since each alone sees the other's changes as given.
//!
//! ```nya
//! #test
//! const every_quest_can_be_finished := fn() {
//!     let found := story.explore_all(context.temporary, &BOOK, .{ &SMITH, &MAYOR }, Tale.{}, .{
//!         deeds = .{ .pay(5) },
//!     }, fn(at, name) name != "mayor" or at.progress[.the_forge].state == .finished)!;
//!     assert found.walk.is_complete and found.quests.never_finished.count == 0;
//! };
//! ```
scope whole;

const .{ arena, convert, list } := scope "std";
const .{ Dialogue, TalkFindings, TalkMove } := scope "engine/dialogue/talk";
const walks := scope "engine/story/explore";
const .{ Book, QuestChange, QuestFindings, QuestsSeen, Situation, SituationMove } := scope "engine/story/quest";

/// Where a game stands in its story: its quests and state, and the talk under way.
pub const Moment := struct(Quest: type, T: type) {
    at: Situation(Quest, T);
    talk: ?struct { dialogue: u32; node: u32; } = .none;
};

pub const MomentMove := union(Quest: type) {
    /// Something outside a talk: with a quest, or a deed.
    world: SituationMove(Quest);
    /// Begins the dialogue at this place in the list.
    talk_begin: u32;
    talk: TalkMove;
    /// Walks away from a talk that has ended.
    talk_leave;
};

pub const WholeOptions := struct(T: type) {
    /// The changes the rest of the game may make at any time, a kill or a find.
    deeds: Slice(*T.Change) = .{};
    /// Whether quests and deeds go on while a talk is under way. It finds more and walks many more states.
    is_world_moving_in_talks: b8 = false;
    walk: walks.ExploreOptions = .{};
};

pub const WholeExplored := struct(Quest: type, T: type) {
    walk: walks.Explored(Moment(Quest, T), MomentMove(Quest));
    /// Both only what was found so far unless `walk.is_complete`.
    quests: QuestFindings(Quest);
    /// One for each dialogue. A dialogue that never begins has all its nodes unreached.
    talks: Slice(*TalkFindings);
};

/// Plays quests and dialogues from a new game with `tale` on, in every order of starting quests, finishing stages,
/// talking and `deeds`. It never fails, stops or abandons a quest, so what only that leads to is not found. The quests
/// are brought up to date after each step, as the game does it. `may_begin` is the game's own rule for who can be
/// talked to by the dialogue's name.
pub const explore_all := fn(
    memory: *mut arena.Arena,
    book: *Book($Quest, $T),
    dialogues: Slice(**Dialogue(T, $Speaker)),
    tale: T,
    options: WholeOptions(T),
    $may_begin: fn(at: *Situation(Quest, T), name: String) -> b8,
) -> Result(WholeExplored(Quest, T), arena.OutOfMemory)
requires T: Hashable + Equatable
{
    @trace("story.explore_all") {
        let mut changes := list.DynamicArray(QuestChange(Quest)).create(memory);
        let mut seen: QuestsSeen(Quest) = .{};
        let mut start: Moment(Quest, T) = .{ at = .{ progress = .{}, tale } };
        let begun := start.at.update(book, &mut changes);
        seen.note(book, begun, changes.items)!;

        let walk := walks.explore(
            memory,
            start,
            options.walk,
            fn[book, dialogues, options](
                moment: *Moment(Quest, T),
                moves: *mut list.DynamicArray(MomentMove(Quest)),
            ) -> Result(void, arena.OutOfMemory) {
                let at := &moment.at;
                if let .some(talk) := moment.talk {
                    let dialogue := dialogues[talk.dialogue];
                    dialogue.moves(talk.node, &at.tale, moves, fn(move) .talk(move))!;
                    if dialogue.nodes[talk.node].kind is .end {
                        _ = moves.push(.talk_leave)!;
                    }
                } else {
                    for index in 0 .. dialogues.count {
                        if may_begin(at, dialogues[index].name) {
                            _ = moves.push(.talk_begin(convert.exact(u32, index)))!;
                        }
                    }
                }
                if moment.talk is .none or options.is_world_moving_in_talks {
                    at.moves(book, moves, fn(move) .world(.quest(move)))!;
                    for deed in 0 .. options.deeds.count {
                        _ = moves.push(.world(.deed(convert.exact(u32, deed))))!;
                    }
                }
            },
            fn[book, dialogues, options, mut changes, mut seen](
                moment: *mut Moment(Quest, T),
                move: *MomentMove(Quest),
            ) -> Result(void, arena.OutOfMemory) {
                changes.clear();
                let at := &mut moment.at;
                switch *move {
                    case .world(own): {
                        let taken := at.take(book, options.deeds, &own, &mut changes);
                        return seen.note(book, taken, changes.items);
                    };
                    case .talk_begin(index): {
                        moment.talk = .some(.{ dialogue = index, node = dialogues[index].enter(&mut at.tale) });
                    };
                    case .talk(own): {
                        let .some(talk) := &mut moment.talk else {
                            // The moves of a talk come only while one is under way.
                            unreachable;
                        };
                        talk.node = dialogues[talk.dialogue].take(talk.node, &mut at.tale, &own);
                    };
                    case .talk_leave: { moment.talk = .none; };
                }
                let settled := at.update(book, &mut changes);
                seen.note(book, settled, changes.items)!;
            },
        )!;

        // The visits of each dialogue's talks, sorted out in one pass over all of them: each dialogue looks only at its own.
        let talk_first := memory.push_slice(u64, dialogues.count + 1)!;
        for visit in walk.visits {
            if let .some(talk) := visit.state.talk {
                talk_first[talk.dialogue + 1] += 1;
            }
        }
        for index in 0 .. dialogues.count {
            talk_first[index + 1] += talk_first[index];
        }
        let talk_filled := memory.copy(talk_first[0 .. dialogues.count])!;
        let talk_visits := memory.push_slice(u32, talk_first[dialogues.count])!;
        for index in 0 .. walk.visits.count {
            if let .some(talk) := walk.visits[index].state.talk {
                talk_visits[talk_filled[talk.dialogue]] = convert.exact(u32, index);
                talk_filled[talk.dialogue] += 1;
            }
        }
        let talks := memory.push_uninitialized(TalkFindings, dialogues.count)!;
        for index in 0 .. convert.exact(u32, dialogues.count) {
            talks[index] = dialogues[index].findings_among(
                memory,
                walk.visits,
                talk_visits[talk_first[index] .. talk_first[index + 1]],
                fn[index](moment: *Moment(Quest, T)) -> ?u32 {
                    let .some(talk) := moment.talk else {
                        return .none;
                    };
                    return if talk.dialogue == index { .some(talk.node) } else { .none };
                },
                fn(moment: *Moment(Quest, T)) &moment.at.tale,
            )!;
        }
        return .value(.{ walk, quests = seen.findings(memory, book)!, talks });
    }
};
