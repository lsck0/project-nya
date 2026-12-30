//! Quests as data over the game's own state: stages that open, finish and unlock by conditions, until one ends the
//! quest.
//!
//! ```nya
//! const Quest := @serialized enum u8 { the_forge = 0; };
//! const BOOK := story.Book(Quest, Tale).of(.{ quests = .{
//!     .{ quest = .the_forge, title = "quest.forge", stages = .{
//!         .{ name = "ask", title = "quest.forge.ask", completes = .some(.tale(.is_set(.met_smith))) },
//!         .{ name = "pay", title = "quest.forge.pay", requires_first = .stage_finished("ask"), gives = .{ .pay(5) },
//!             is_ending = true },
//!     } },
//! } });
//! BOOK.start(&mut save.progress, &mut save.tale, .the_forge, &mut changes)!;
//! BOOK.update(&mut save.progress, &mut save.tale, &mut changes)!;
//! ```
scope quest;

const .{ arena, convert, error, hash, io, list, live, log, math, meta, text } := scope "std";
const condition := scope "engine/rules/condition";
const .{ Became, Restored, Restoring, Saved, table_save } := scope "engine/behaviour/restored";
const .{ Keyed, name_of } := scope "std/keyed";
const walks := scope "engine/story/explore";
const .{ Tale } := scope "engine/story/tale";

pub const STAGES_MAX: u64 = 16;

/// What a quest asks: of the other quests, of its own stages, and of the game.
pub const QuestCheck := union(Quest: type, T: type) {
    @implicit tale: T.Check;
    quest_finished: Quest;
    /// Stages of the same quest by name.
    stage_finished: String;
    stage_unfinished: String;
};

pub const Stage := struct(Quest: type, T: type) {
    /// Its id in saves and conditions, unique in its quest.
    name: String;
    /// The hash of `name` that progress knows it by, worked out once by `Book.of`. 0 where it was not, and then `id_of`
    /// hashes the name.
    id: u64 = 0;
    /// What the player reads, a key of the game's texts.
    title: String;
    /// It is open while this holds, and locked again when it no longer does.
    requires_first: condition.Condition(QuestCheck(Quest, T)) = .always;
    /// It finishes once this holds. `.none` waits for `Book.stage_finish`.
    completes: ?condition.Condition(QuestCheck(Quest, T)) = .none;
    /// What finishing it changes, once for good: a quest that is taken up again gives nothing a second time, unless it
    /// `is_repeatable`.
    gives: Slice(*T.Change) = .{};
    /// Whether finishing it finishes the quest. A quest may have several such endings.
    is_ending: b8 = false;
};

pub const QuestKind := enum u8 {
    side;
    chapter;
};

pub const Definition := struct(Quest: type, T: type) {
    /// Its name in the enum is its id in saves for good. Given to another quest, that one takes over the progress.
    quest: Quest;
    title: String;
    kind: QuestKind = .side;
    /// Whether it starts by itself as soon as `requires_first` holds.
    is_automatic: b8 = false;
    /// Whether it may be started again once it is finished, and its stages give again each time it is taken up. What
    /// asks for it to be finished keeps holding while it runs again. Where its stages' conditions still hold, a `start`
    /// finishes it and gives at once.
    is_repeatable: b8 = false;
    requires_first: condition.Condition(QuestCheck(Quest, T)) = .always;
    stages: Slice(*Stage(Quest, T));
};

pub const Book := struct(Quest: type, T: type) {
    quests: Slice(*Definition(Quest, T));
} requires Quest: Enumeration + Equatable and T: Tale;

pub const BookProblem := union(Quest: type) {
    missing_quest: Quest;
    quest_twice: Quest;
    no_stages: Quest;
    too_many_stages: Quest;
    /// No stage ends it, so it could never finish.
    no_ending: Quest;
    stage_twice: struct { quest: Quest; stage: String; };
    unknown_stage: struct { quest: Quest; stage: String; };
    /// It waits on itself, or on stages and quests that wait on it.
    unreachable_stage: struct { quest: Quest; stage: String; };
    /// It waits on quests that can never finish.
    unreachable_quest: Quest;
    /// A quest's own condition asks for a stage, before the quest has any.
    stage_before_quest: Quest;
    /// A condition of the quest or of its stages nests deeper than `condition.DEPTH_MAX`.
    too_deep: Quest;
};

pub const BookProblem.format := fn(
    problem: *BookProblem($Quest),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *problem {
        case .missing_quest(quest): { out.write(f"the book has no quest `{quest}`")!; };
        case .quest_twice(quest): { out.write(f"the book has the quest `{quest}` twice")!; };
        case .no_stages(quest): { out.write(f"the quest `{quest}` has no stages")!; };
        case .too_many_stages(quest): { out.write(f"the quest `{quest}` has more than {STAGES_MAX} stages")!; };
        case .no_ending(quest): { out.write(f"no stage ends the quest `{quest}`, so it could never finish")!; };
        case .stage_twice(at): { out.write(f"the quest `{at.quest}` has two stages `{at.stage}`")!; };
        case .unknown_stage(at): { out.write(f"the quest `{at.quest}` has no stage `{at.stage}`")!; };
        case .unreachable_stage(at): {
            out.write(f"the stage `{at.stage}` of the quest `{at.quest}` can never finish, it waits on itself")!;
        };
        case .unreachable_quest(quest): { out.write(f"the quest `{quest}` can never start")!; };
        case .stage_before_quest(quest): {
            out.write(f"the quest `{quest}` asks for one of its stages before it starts")!;
        };
        case .too_deep(quest): {
            out.write(f"a condition of the quest `{quest}` nests more than {condition.DEPTH_MAX} deep")!;
        };
    }
};

/// `book` itself once every quest is in it once and every stage named is there. Called on a constant, a failure is the
/// build's.
pub const Book.checked := fn(book: Book($Quest, $T)) -> Result(Book(Quest, T), BookProblem(Quest)) {
    for wanted in meta.values(Quest) {
        let mut found: u32 = 0;
        for definition in book.quests {
            found += if definition.quest == *wanted { 1 } else { 0 };
        }
        if found != 1 {
            return .error(if found == 0 { .missing_quest(*wanted) } else { .quest_twice(*wanted) });
        }
    }
    for definition in book.quests {
        let quest := definition.quest;
        if definition.stages.count == 0 {
            return .error(.no_stages(quest));
        }
        if definition.stages.count > STAGES_MAX {
            return .error(.too_many_stages(quest));
        }
        // First of all that looks into a condition, since the rest go as deep as one may nest.
        if definition.is_too_deep() {
            return .error(.too_deep(quest));
        }
        if names_stage(&definition.requires_first) {
            return .error(.stage_before_quest(quest));
        }
        let mut has_ending := false;
        for index in 0 .. definition.stages.count {
            let stage := &definition.stages[index];
            has_ending = has_ending or stage.is_ending;
            if definition.stage_index(stage.name) != .some(index) {
                return .error(.stage_twice(.{ quest, stage = stage.name }));
            }
            stages_check(definition, &stage.requires_first)!;
            if let .some(completes) := stage.completes {
                stages_check(definition, &completes)!;
            }
        }
        if not has_ending {
            return .error(.no_ending(quest));
        }
    }
    book.reach_check()!;
    return .value(book);
};

/// `source` checked while compiling, a mistake reported at the stage's name or the quest's title in the code or in the
/// `.nc` file.
pub const Book.of := fn($source: Book($Quest, $T)) -> Book(Quest, T) {
    switch source.checked() {
        case .value(sound): { return sound.ids_made(); };
        case .error(problem): { meta.fail_at_value(source.place_of(&problem), f"{problem}"); };
    }
};

/// The book with the id of every stage worked out, so that a running game never hashes a name to line a quest up.
const Book.ids_made := fn(book: Book($Quest, $T)) -> Book(Quest, T) {
    let memory := meta.arena();
    let .value(quests) := memory.push_slice(Definition(Quest, T), book.quests.count) else {
        meta.trap(.out_of_memory, "the stage ids of a book");
    };
    for position in 0 .. book.quests.count {
        let definition := &book.quests[position];
        let .value(stages) := memory.push_slice(Stage(Quest, T), definition.stages.count) else {
            meta.trap(.out_of_memory, "the stage ids of a book");
        };
        for index in 0 .. stages.count {
            stages[index] = definition.stages[index];
            stages[index].id = stage_id(definition.stages[index].name);
        }
        quests[position] = *definition;
        quests[position].stages = stages;
    }
    return .{ quests };
};

const Stage.id_of := fn(stage: *Stage($Quest, $T)) -> u64 {
    return if stage.id != 0 { stage.id } else { stage_id(stage.name) };
};

const Book.place_of := fn(book: *Book($Quest, $T), problem: *BookProblem(Quest)) -> String {
    return switch *problem {
        case .stage_twice(at), .unknown_stage(at), .unreachable_stage(at): { at.stage };
        case .missing_quest(_): { if book.quests.count == 0 { "" } else { book.quests[0].title } };
        case .quest_twice(quest), .no_stages(quest), .too_many_stages(quest), .no_ending(quest),
            .stage_before_quest(quest), .too_deep(quest), .unreachable_quest(quest): {
                book.get(quest).title
            };
    };
};

/// What may ever finish, by the quests' places in the enum and the stages' in the quest.
const Reach := struct(Quest: type) {
    quests: Keyed(Quest, b8) = .{};
    stages: Keyed(Quest, b8[STAGES_MAX]) = .{};
};

/// Whether every quest and stage may finish when the game's own checks may all hold. What waits only on what waits on
/// it never does.
const Book.reach_check := fn(book: *Book($Quest, $T)) -> Result(void, BookProblem(Quest)) {
    let mut reach: Reach(Quest) = .{};
    // Each pass finds one more or is the last.
    loop limit iterations meta.values(Quest).count * (STAGES_MAX + 1) + 1 {
        let mut is_moved := false;
        for definition in book.quests {
            let quest := definition.quest;
            if not may_hold(definition, &reach, &definition.requires_first) {
                continue;
            }
            for index in 0 .. definition.stages.count {
                let stage := &definition.stages[index];
                if reach.stages[quest][index] or not may_hold(definition, &reach, &stage.requires_first) {
                    continue;
                }
                if let .some(completes) := stage.completes and not may_hold(definition, &reach, &completes) {
                    continue;
                }
                reach.stages[quest][index] = true;
                is_moved = true;
                if stage.is_ending {
                    *reach.quests[quest] = true;
                }
            }
        }
        if not is_moved {
            break;
        }
    }
    for definition in book.quests {
        let quest := definition.quest;
        if not may_hold(definition, &reach, &definition.requires_first) {
            return .error(.unreachable_quest(quest));
        }
        for index in 0 .. definition.stages.count {
            if not reach.stages[quest][index] {
                return .error(.unreachable_stage(.{ quest, stage = definition.stages[index].name }));
            }
        }
    }
};

const may_hold := fn(
    definition: *Definition($Quest, $T),
    reach: *Reach(Quest),
    wanted: *condition.Condition(QuestCheck(Quest, T)),
) -> b8
limit depth condition.DEPTH_MAX
{
    switch *wanted {
        case .always, .none_of(_): { return true; };
        case .check(check): {
            return switch check {
                case .tale(_), .stage_unfinished(_): { true };
                case .quest_finished(other): { *reach.quests[other] };
                case .stage_finished(name): {
                    if let .some(index) := definition.stage_index(name) {
                        reach.stages[definition.quest][index]
                    } else {
                        false
                    }
                };
            };
        };
        case .all(parts): {
            for part in parts {
                if not may_hold(definition, reach, part) {
                    return false;
                }
            }
            return true;
        };
        case .any(parts): {
            for part in parts {
                if may_hold(definition, reach, part) {
                    return true;
                }
            }
            return false;
        };
    }
};

const Definition.stage_index := fn(definition: *Definition($Quest, $T), name: String) -> ?u64 {
    for index in 0 .. definition.stages.count {
        if definition.stages[index].name == name {
            return .some(index);
        }
    }
    return .none;
};

const Definition.is_too_deep := fn(definition: *Definition($Quest, $T)) -> b8 {
    if definition.requires_first.checked() is .error(_) {
        return true;
    }
    for stage in definition.stages {
        let is_completing_too_deep := if let .some(completes) := stage.completes { completes.checked() is .error(
            _,
        ) } else {
            false
        };
        if stage.requires_first.checked() is .error(_) or is_completing_too_deep {
            return true;
        }
    }
    return false;
};

const parts_of := fn(wanted: *condition.Condition($Check)) -> Slice(*condition.Condition(Check)) {
    return switch *wanted {
        case .all(parts), .any(parts), .none_of(parts): { parts };
        case .always, .check(_): { .{} };
    };
};

const names_stage := fn(wanted: *condition.Condition(QuestCheck($Quest, $T))) -> b8
limit depth condition.DEPTH_MAX
{
    if let .check(check) := *wanted {
        return check is .stage_finished(_) or check is .stage_unfinished(_);
    }
    for part in parts_of(wanted) {
        if names_stage(part) {
            return true;
        }
    }
    return false;
};

const stages_check := fn(
    definition: *Definition($Quest, $T),
    wanted: *condition.Condition(QuestCheck(Quest, T)),
) -> Result(void, BookProblem(Quest))
limit depth condition.DEPTH_MAX
{
    if let .check(check) := *wanted {
        switch check {
            case .stage_finished(name), .stage_unfinished(name): {
                if definition.stage_index(name) is .none {
                    return .error(.unknown_stage(.{ quest = definition.quest, stage = name }));
                }
            };
            case .tale(_), .quest_finished(_): {};
        }
    }
    for part in parts_of(wanted) {
        stages_check(definition, part)!;
    }
};

// PROGRESS

@serialized
pub const QuestState := enum u8 {
    inactive = 0;
    active = 1;
    finished = 2;
    failed = 3;
    abandoned = 4;
};

@serialized
pub const StageState := enum u8 {
    locked = 0;
    open = 1;
    finished = 2;
    /// The quest ended without it.
    closed = 3;
};

/// A stage by a hash of its name, so progress outlives an edit that moves the stages, in a save and in a running game
/// alike, and holds nothing of the book.
pub const StageProgress := struct {
    /// 0 for no stage.
    id: u64 = 0;
    state: StageState = .locked;
    /// Whether it gave what it gives. It stays when the quest is left, so nothing is given twice.
    has_given: b8 = false;
    /// Whether the book has it no longer and it is here only so as not to give again.
    is_remembered: b8 = false;
};

/// Saves hold it, so what it gives for a name may never change.
const stage_id := fn(name: String) -> u64 {
    return hash.wyhash(name.bytes());
};

pub const QuestProgress := struct {
    state: QuestState = .inactive;
    /// Whether it ever was, which stays when a repeatable one is started again.
    was_finished: b8 = false;
    /// In the order of the quest's stages. The places behind them remember stages that gave and that the book no longer
    /// has, so none gives a second time when a later book has it back.
    stages: StageProgress[STAGES_MAX] = .{};
};

/// How far one player is, a new one nowhere: `.{}`. Save `progress.save()`, by the quests' names, and
/// `Book.restore` takes it back. Read the save with `skipped` in the options, as `engine/save` does, or a quest that
/// the enum no longer has makes the whole of it fail.
pub const Progress := struct(Quest: type) {
    quests: Keyed(Quest, QuestProgress) = .{};
} requires Quest: Enumeration;

pub const Progress.(_[_]) := fn(progress: *Progress($Quest), quest: Quest) -> *QuestProgress {
    return progress.quests[quest];
};

pub const Progress.(_[_]) := fn(progress: *mut Progress($Quest), quest: Quest) -> *mut QuestProgress {
    return progress.quests[quest];
};

pub const Progress.save := fn(progress: *Progress($Quest)) -> Saved(Quest, QuestProgress) {
    return table_save(&progress.quests);
};

const INACTIVE: u64 = 0;
const ACTIVE: u64 = 1;
const FINISHED: u64 = 2;
const FAILED: u64 = 3;
const ABANDONED: u64 = 4;
const STAGES_OPEN: u64 = 5;

pub const Progress.KIND: live.Kind = .{
    name = "story quests",
    numbers = .{
        .{ name = "inactive" },
        .{ name = "active" },
        .{ name = "finished" },
        .{ name = "failed" },
        .{ name = "abandoned" },
        .{ name = "stages open" },
    },
};

pub const Progress.show := fn(progress: *Progress($Quest), object: live.Object) {
    let mut counts: u64[6] = meta.zero(u64[6]);
    for (_, quest) in progress.quests.walk() {
        let number := switch quest.state {
            case .inactive: { INACTIVE };
            case .active: { ACTIVE };
            case .finished: { FINISHED };
            case .failed: { FAILED };
            case .abandoned: { ABANDONED };
        };
        counts[number] += 1;
        for stage in quest.stages[..] {
            counts[STAGES_OPEN] += if stage.state == .open { 1 } else { 0 };
        }
    }
    for number in 0 .. counts.count {
        context.live.set(object, number, counts[number]);
    }
};

pub const ChangeKind := enum u8 {
    quest_started;
    quest_stopped;
    quest_finished;
    quest_failed;
    quest_abandoned;
    stage_opened;
    stage_locked;
    stage_finished;
    stage_closed;
};

/// What happened, for a journal, a sound or a toast.
pub const QuestChange := struct(Quest: type) {
    kind: ChangeKind;
    quest: Quest;
    /// "" for one of the quest itself.
    stage: String = "";
};

pub const QuestError := union(Quest: type) {
    /// `start` of one that is active, or finished and not repeatable.
    already_started: Quest;
    /// What it requires does not hold; `Book.reasons` says which part.
    not_yet: Quest;
    not_active: Quest;
    unknown_stage: String;
    stage_not_open: String;
    /// The tale's `holds` keeps changing its answers although nothing was applied, the one way a checked book never
    /// comes to rest. The progress stands where the last pass left it.
    never_settles: Quest;
    /// Whatever was done stands and is among the changes, and every reward with it. The next `update` goes on from
    /// there.
    out_of_memory;
};

pub const QuestError.format := fn(
    failure: *QuestError($Quest),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *failure {
        case .already_started(quest): { out.write(f"the quest `{quest}` has started already")!; };
        case .not_yet(quest): { out.write(f"the quest `{quest}` cannot start before what it requires holds")!; };
        case .not_active(quest): { out.write(f"the quest `{quest}` is not active")!; };
        case .unknown_stage(name): { out.write(f"the quest has no stage `{name}`")!; };
        case .stage_not_open(name): { out.write(f"the stage `{name}` is not open")!; };
        case .never_settles(quest): { out.write(f"the quests change each other for ever, `{quest}` among them")!; };
        case .out_of_memory: { out.write("there is no memory for the list of changes")!; };
    }
};

/// What one step works on.
const Walk := struct(Quest: type, T: type) {
    book: *Book(Quest, T);
    progress: *mut Progress(Quest);
    tale: *mut T;
    changes: *mut list.DynamicArray(QuestChange(Quest));
    /// Whether `changes` has room for the rest of this pass.
    has_room: b8 = false;
};

const Walk.holds := fn(
    walk: *Walk($Quest, $T),
    quest: Quest,
    wanted: *condition.Condition(QuestCheck(Quest, T)),
) -> b8 {
    return quest_holds(walk.progress, walk.tale, quest, wanted);
};

const quest_holds := fn(
    progress: *Progress($Quest),
    tale: *$T,
    quest: Quest,
    wanted: *condition.Condition(QuestCheck(Quest, T)),
) -> b8 {
    return wanted.holds(fn[progress, tale, quest](check) check_holds(progress, tale, quest, check));
};

const check_holds := fn(progress: *Progress($Quest), tale: *$T, quest: Quest, check: *QuestCheck(Quest, T)) -> b8 {
    return switch *check {
        case .tale(own): { tale.holds(&own) };
        case .quest_finished(other): { progress[other].was_finished };
        case .stage_finished(name): { progress[quest].stage(name) == .finished };
        case .stage_unfinished(name): { progress[quest].stage(name) != .finished };
    };
};

pub const QuestProgress.stage := fn(progress: *QuestProgress, name: String) -> StageState {
    return if let .some(one) := progress.stage_named(name) { one.state } else { .locked };
};

/// Room was made for it before anything changed.
const Walk.note := fn(walk: *mut Walk($Quest, $T), kind: ChangeKind, quest: Quest, stage: String = "") {
    let pushed := walk.changes.push(.{ kind, quest, stage });
    assert pushed is .value(_);
};

/// The most changes one look at a quest makes: a stage opens or locks, finishes, and closes, and the quest is put
/// right, starts and ends.
const Definition.changes_max := fn(definition: *Definition($Quest, $T)) -> u64 {
    return definition.stages.count * 3 + 3;
};

/// Makes room for more changes. Asked before anything changes, so a refused allocation never stands between a stage and
/// what it gives.
const Walk.room_make := fn(walk: *mut Walk($Quest, $T), count: u64) -> Result(void, arena.OutOfMemory) {
    let needed := walk.changes.items.count + count;
    if needed > walk.changes.capacity {
        walk.changes.reserve(math.max(needed, walk.changes.capacity * 2))!;
    }
};

/// Called before each change of a pass. The first makes room for all the pass may bring, and a pass that changes
/// nothing asks for none. A quest that is neither active nor may start by itself changes nothing in it.
const Walk.pass_room_make := fn(walk: *mut Walk($Quest, $T)) -> Result(void, arena.OutOfMemory) {
    if walk.has_room {
        return;
    }
    let mut count: u64 = 0;
    for definition in walk.book.quests {
        let state := walk.progress[definition.quest].state;
        if state == .active or (state == .inactive and definition.is_automatic) {
            count += definition.changes_max();
        }
    }
    walk.room_make(count)!;
    walk.has_room = true;
};

/// Lines the stages up with the book's after a hot reload, puts right what no longer fits, and logs both.
const Walk.align := fn(
    walk: *mut Walk($Quest, $T),
    definition: *Definition(Quest, T),
) -> Result(void, arena.OutOfMemory) {
    let progress := walk.progress[definition.quest];
    if not progress.is_lined_up(definition) {
        let gone := progress.stages_gone(definition);
        if gone > 0 {
            log.warn("a quest no longer has stages its progress knew", .{ quest = definition.quest, stages = gone });
        }
        let forgotten := stages_take(progress, definition);
        if forgotten > 0 {
            log.warn(
                "a quest has no room to remember stages that gave, and they give again if they come back",
                .{ quest = definition.quest, stages = forgotten },
            );
        }
    }
    let before := *progress;
    let was_active := before.state == .active;
    if was_active and progress.has_ended(definition) {
        walk.room_make(definition.stages.count + 1)!;
    }
    if repair(progress, definition) {
        log.warn(
            "a quest's progress did not fit its stages and was put right",
            .{ quest = definition.quest, state = progress.state },
        );
        if was_active and progress.state == .finished {
            walk.note(.quest_finished, definition.quest);
            for index in 0 .. definition.stages.count {
                if before.stages[index].state == .open {
                    walk.note(.stage_closed, definition.quest, definition.stages[index].name);
                }
            }
        }
    }
};

/// Whether an ending of it is finished.
const QuestProgress.has_ended := fn(progress: *QuestProgress, definition: *Definition($Quest, $T)) -> b8 {
    for index in 0 .. definition.stages.count {
        if definition.stages[index].is_ending and progress.stages[index].state == .finished {
            return true;
        }
    }
    return false;
};

const QuestProgress.is_lined_up := fn(progress: *QuestProgress, definition: *Definition($Quest, $T)) -> b8 {
    for index in 0 .. STAGES_MAX {
        let one := &progress.stages[index];
        if index < definition.stages.count {
            if one.id != definition.stages[index].id_of() {
                return false;
            }
        } else if one.id != 0 and (not one.is_remembered or progress.has_id(one.id, index)) {
            return false;
        }
    }
    return true;
};

/// Whether one of the first `count` stages has it.
const QuestProgress.has_id := fn(progress: *QuestProgress, id: u64, count: u64) -> b8 {
    for one in progress.stages[0 .. count] {
        if one.id == id {
            return true;
        }
    }
    return false;
};

const QuestProgress.has_twice := fn(progress: *QuestProgress) -> b8 {
    for index in 0 .. STAGES_MAX {
        let id := progress.stages[index].id;
        if id != 0 and progress.has_id(id, index) {
            return true;
        }
    }
    return false;
};

/// Whether it was started ever, as far as it tells.
const QuestProgress.was_started := fn(progress: *QuestProgress) -> b8 {
    let mut has_given := false;
    for one in progress.stages[..] {
        has_given = has_given or one.has_given;
    }
    return has_given or progress.state != .inactive;
};

/// Sets what a quest's own rules never lead to, as a damaged save or an edit of the book leaves it, to what they allow,
/// and returns whether it had to. An active quest whose ending is finished is finished, or nothing would ever end it.
/// Nothing is given for any of it, and a finished stage counts as one that gave.
const repair := fn(progress: *mut QuestProgress, definition: *Definition($Quest, $T)) -> b8 {
    let mut is_repaired := false;
    if progress.state == .active and progress.has_ended(definition) {
        progress.state = .finished;
        is_repaired = true;
    }
    progress.was_finished = progress.was_finished or progress.state == .finished;
    for index in 0 .. definition.stages.count {
        let stage := &mut progress.stages[index];
        let fitting: StageState = switch progress.state {
            case .active: { if stage.state == .closed { .locked } else { stage.state } };
            case .inactive, .abandoned: { .locked };
            case .finished, .failed: { if stage.state == .finished { .finished } else { .closed } };
        };
        let has_given := stage.has_given or stage.state == .finished;
        if stage.state != fitting or stage.has_given != has_given {
            stage.state = fitting;
            stage.has_given = has_given;
            is_repaired = true;
        }
    }
    return is_repaired;
};

/// How many stages it knows that the quest does not have, without those already known to be gone.
const QuestProgress.stages_gone := fn(progress: *QuestProgress, definition: *Definition($Quest, $T)) -> u32 {
    let mut gone: u32 = 0;
    for one in progress.stages[..] {
        let mut is_there := one.id == 0 or one.is_remembered;
        for stage in definition.stages {
            is_there = is_there or stage.id_of() == one.id;
        }
        gone += if is_there { 0 } else { 1 };
    }
    return gone;
};

/// The stages in the book's order, and behind them those that gave and are gone. One new to a quest that is over is a
/// branch not taken. Returns how many of the gone ones had no room.
const stages_take := fn(progress: *mut QuestProgress, definition: *Definition($Quest, $T)) -> u32 {
    let before := *progress;
    let is_over := before.state == .finished or before.state == .failed;
    progress.stages = .{};
    for index in 0 .. definition.stages.count {
        let id := definition.stages[index].id_of();
        let known := before.stage_known(id);
        progress.stages[index] = .{
            id,
            state = if is_over and known.state == .locked { .closed } else { known.state },
            has_given = known.has_given,
        };
    }
    let mut count := definition.stages.count;
    let mut forgotten: u32 = 0;
    for one in before.stages[..] {
        if one.id == 0 or not before.stage_known(one.id).has_given or progress.has_id(one.id, count) {
            continue;
        }
        if count == STAGES_MAX {
            forgotten += 1;
            continue;
        }
        progress.stages[count] = .{ id = one.id, has_given = true, is_remembered = true };
        count += 1;
    }
    return forgotten;
};

/// The stage with this id, one never reached where there is none. A damaged save may have it twice, and then it gave if
/// any of them did.
const QuestProgress.stage_known := fn(progress: *QuestProgress, id: u64) -> StageProgress {
    let mut known: StageProgress = .{};
    for one in progress.stages[..] {
        if one.id == id {
            known = .{
                id,
                state = if known.id == 0 { one.state } else { known.state },
                has_given = known.has_given or one.has_given or one.state == .finished,
            };
        }
    }
    return known;
};

const QuestProgress.stage_named := fn(progress: *QuestProgress, name: String) -> ?StageProgress {
    let id := stage_id(name);
    for one in progress.stages[..] {
        if one.id == id {
            return .some(*one);
        }
    }
    return .none;
};

const Walk.open := fn(walk: *mut Walk($Quest, $T), definition: *Definition(Quest, T)) {
    walk.leave(definition, .active, .locked, .quest_started);
};

/// Ends or restarts a quest: each stage that is not finished becomes `rest`, and with `.locked` the finished ones too.
const Walk.leave := fn(
    walk: *mut Walk($Quest, $T),
    definition: *Definition(Quest, T),
    state: QuestState,
    rest: StageState,
    kind: ChangeKind,
) {
    let progress := walk.progress[definition.quest];
    progress.state = state;
    progress.was_finished = progress.was_finished or state == .finished;
    walk.note(kind, definition.quest);
    for index in 0 .. definition.stages.count {
        let stage := &mut progress.stages[index];
        let name := definition.stages[index].name;
        if rest == .locked {
            stage.state = .locked;
        } else if stage.state != .finished {
            stage.state = rest;
            walk.note(.stage_closed, definition.quest, name);
        }
    }
};

const Walk.stage_complete := fn(walk: *mut Walk($Quest, $T), definition: *Definition(Quest, T), index: u64) {
    let stage := &definition.stages[index];
    let own := &mut walk.progress[definition.quest].stages[index];
    own.state = .finished;
    walk.note(.stage_finished, definition.quest, stage.name);
    if not own.has_given or definition.is_repeatable {
        own.has_given = true;
        for change in stage.gives {
            walk.tale.apply(change);
        }
    }
    if stage.is_ending {
        walk.leave(definition, .finished, .closed, .quest_finished);
    }
};

/// One look at every quest. The last one that moved, `.none` once all rest. An allocation is refused before the first
/// change or not at all, so the next `update` begins with the very same look.
const Walk.pass := fn(walk: *mut Walk($Quest, $T)) -> Result(?Quest, arena.OutOfMemory) {
    walk.has_room = false;
    let mut moved: ?Quest = .none;
    for definition in walk.book.quests {
        let quest := definition.quest;
        let progress := walk.progress[quest];
        if progress.state == .inactive and definition.is_automatic and walk.holds(quest, &definition.requires_first) {
            walk.pass_room_make()!;
            walk.open(definition);
            moved = .some(quest);
        }
        for index in 0 .. definition.stages.count {
            // An ending stage before this one may just have finished the quest.
            if progress.state != .active {
                break;
            }
            let stage := &definition.stages[index];
            let state := &mut progress.stages[index].state;
            let is_reachable := walk.holds(quest, &stage.requires_first);
            if *state == .locked and is_reachable {
                walk.pass_room_make()!;
                *state = .open;
                walk.note(.stage_opened, quest, stage.name);
                moved = .some(quest);
            } else if *state == .open and not is_reachable {
                walk.pass_room_make()!;
                *state = .locked;
                walk.note(.stage_locked, quest, stage.name);
                moved = .some(quest);
            }
            if *state == .open and let .some(completes) := stage.completes and walk.holds(quest, &completes) {
                walk.pass_room_make()!;
                walk.stage_complete(definition, index);
                moved = .some(quest);
            }
        }
    }
    return .value(moved);
};

const Walk.settle := fn(walk: *mut Walk($Quest, $T)) -> Result(void, QuestError(Quest)) {
    @trace("story.quest.update") {
        let mut steps: u64 = 0;
        for definition in walk.book.quests {
            walk.align(definition)!;
            steps += definition.stages.count + 1;
        }
        // Each quest starts and ends once and each stage finishes once, and only that changes an answer. Between two
        // such steps a pass opens or locks what the last one decided, so a tale that answers alike comes to rest in
        // these.
        for _ in 0 .. steps * 4 {
            if walk.pass()! is .none {
                return .value(.{});
            }
        }
        let moving := walk.pass()!;
        if let .some(quest) := moving {
            log.error("the quests never settle", .{ quest });
            return .error(.never_settles(quest));
        }
        return .value(.{});
    }
};

const Book.walk_of := fn(
    book: *Book($Quest, $T),
    progress: *mut Progress(Quest),
    tale: *mut T,
    changes: *mut list.DynamicArray(QuestChange(Quest)),
) -> Walk(Quest, T) {
    return .{ book, progress, tale, changes };
};

pub const Book.get := fn(book: *Book($Quest, $T), quest: Quest) -> *Definition(Quest, T) {
    for definition in book.quests {
        if definition.quest == quest {
            return definition;
        }
    }
    // `checked` found every quest in the book.
    unreachable;
};

/// Brings every quest up to the state as it is now, and appends what changed. Call it when the state changed, with one
/// list that is cleared and kept, since room for all that a pass could change is made before its first change.
pub const Book.update := fn(
    book: *Book($Quest, $T),
    progress: *mut Progress(Quest),
    tale: *mut T,
    changes: *mut list.DynamicArray(QuestChange(Quest)),
) -> Result(void, QuestError(Quest)) {
    let mut walk := book.walk_of(progress, tale, changes);
    return walk.settle();
};

/// Starts a quest, or takes up from its beginning one that failed, was abandoned, or is finished and `is_repeatable`.
pub const Book.start := fn(
    book: *Book($Quest, $T),
    progress: *mut Progress(Quest),
    tale: *mut T,
    quest: Quest,
    changes: *mut list.DynamicArray(QuestChange(Quest)),
) -> Result(void, QuestError(Quest)) {
    let definition := book.get(quest);
    let mut walk := book.walk_of(progress, tale, changes);
    walk.align(definition)!;
    let state := progress[quest].state;
    if state == .active or (state == .finished and not definition.is_repeatable) {
        return .error(.already_started(quest));
    }
    if not quest_holds(progress, tale, quest, &definition.requires_first) {
        return .error(.not_yet(quest));
    }
    walk.room_make(definition.changes_max())!;
    walk.open(definition);
    return walk.settle();
};

pub const Leaving := enum u8 {
    /// As if it had never started, so an automatic one may start again.
    stopped;
    /// Its open stages close.
    failed;
    /// The player let go of it.
    abandoned;
};

pub const Book.leave := fn(
    book: *Book($Quest, $T),
    progress: *mut Progress(Quest),
    tale: *mut T,
    quest: Quest,
    how: Leaving,
    changes: *mut list.DynamicArray(QuestChange(Quest)),
) -> Result(void, QuestError(Quest)) {
    let definition := book.get(quest);
    let mut walk := book.walk_of(progress, tale, changes);
    walk.align(definition)!;
    if progress[quest].state != .active {
        return .error(.not_active(quest));
    }
    walk.room_make(definition.changes_max())!;
    switch how {
        case .stopped: { walk.leave(definition, .inactive, .locked, .quest_stopped); };
        case .failed: { walk.leave(definition, .failed, .closed, .quest_failed); };
        case .abandoned: { walk.leave(definition, .abandoned, .locked, .quest_abandoned); };
    }
    return walk.settle();
};

/// Finishes an open stage, the way of one without `completes`.
pub const Book.stage_finish := fn(
    book: *Book($Quest, $T),
    progress: *mut Progress(Quest),
    tale: *mut T,
    quest: Quest,
    stage: String,
    changes: *mut list.DynamicArray(QuestChange(Quest)),
) -> Result(void, QuestError(Quest)) {
    let definition := book.get(quest);
    let index := definition.stage_index(stage).or_error(.unknown_stage(stage))!;
    let mut walk := book.walk_of(progress, tale, changes);
    walk.align(definition)!;
    if progress[quest].state != .active {
        return .error(.not_active(quest));
    }
    if progress[quest].stages[index].state != .open {
        return .error(.stage_not_open(stage));
    }
    walk.room_make(definition.changes_max())!;
    walk.stage_complete(definition, index);
    return walk.settle();
};

/// A save's progress, and what became of each quest and each stage in it. It tells no `QuestChange`, so a journal is
/// made from the progress anew.
pub const Book.restore := fn(
    book: *Book($Quest, $T),
    memory: *mut arena.Arena,
    saved: *Saved(Quest, QuestProgress),
) -> Result(struct { progress: Progress(Quest); restored: Restored; }, arena.OutOfMemory) {
    let mut progress: Progress(Quest) = .{};
    let mut restoring := Restoring.create(memory);
    restoring.table("quest", &mut progress.quests, saved)!;
    for definition in book.quests {
        let one := progress[definition.quest];
        let within := name_of(definition.quest);
        // One that never started has no stages to lose or keep.
        if one.was_started() {
            let gone := one.stages_gone(definition);
            if gone > 0 {
                restoring.add(.{ kind = "stages", name = "no longer there", within, became = .gone, count = gone })!;
            }
            for stage in definition.stages {
                let became: Became = if one.stage_named(stage.name) is .some(_) { .kept } else { .fresh };
                restoring.add(.{ kind = "stage", name = stage.name, within, became })!;
            }
        }
        let has_twice := one.has_twice();
        let forgotten := stages_take(one, definition);
        if forgotten > 0 {
            restoring.add(
                .{ kind = "stages", name = "gave and are forgotten", within, became = .gone, count = forgotten },
            )!;
        }
        if repair(one, definition) or has_twice {
            restoring.add(.{ kind = "quest", name = within, became = .repaired })!;
        }
    }
    return .value(.{ progress, restored = restoring.finish("quests") });
};

/// Why something of a quest does not happen: each part of its condition with its answer.
pub const Book.reasons := fn(
    book: *Book($Quest, $T),
    memory: *mut arena.Arena,
    progress: *Progress(Quest),
    tale: *T,
    quest: Quest,
    stage: ?String,
) -> Result(Slice(*condition.Line(QuestCheck(Quest, T))), QuestError(Quest)) {
    let definition := book.get(quest);
    let mut wanted := &definition.requires_first;
    if let .some(name) := stage {
        let one := &definition.stages[definition.stage_index(name).or_error(.unknown_stage(name))!];
        wanted = &one.requires_first;
        if progress[quest].stage(name) == .open and let .some(completes) := &one.completes {
            wanted = completes;
        }
    }
    let lines := wanted.explain(fn[progress, tale, quest](check) check_holds(progress, tale, quest, check), memory)!;
    return .value(lines);
};

/// What a player can do with the quests now, the moves a walk of every branch takes.
pub const QuestMove := union(Quest: type) {
    start: Quest;
    finish: struct { quest: Quest; stage: String; };
};

/// Appends each quest that can be started and was not yet, and each open stage that waits to be finished by the game.
/// Taking a quest up again is no move, since it opens the same stages once more.
pub const Book.moves := fn(
    book: *Book($Quest, $T),
    progress: *Progress(Quest),
    tale: *T,
    moves: *mut list.DynamicArray($Move),
    $move_of: fn(move: QuestMove(Quest)) -> Move,
) -> Result(void, arena.OutOfMemory) {
    for definition in book.quests {
        let quest := definition.quest;
        let state := progress[quest].state;
        if state == .inactive and quest_holds(progress, tale, quest, &definition.requires_first) {
            _ = moves.push(move_of(.start(quest)))!;
        }
        if state != .active {
            continue;
        }
        for stage in definition.stages {
            if stage.completes is .none and progress[quest].stage(stage.name) == .open {
                _ = moves.push(move_of(.finish(.{ quest, stage = stage.name })))!;
            }
        }
    }
};

pub const Book.take := fn(
    book: *Book($Quest, $T),
    progress: *mut Progress(Quest),
    tale: *mut T,
    move: *QuestMove(Quest),
    changes: *mut list.DynamicArray(QuestChange(Quest)),
) -> Result(void, QuestError(Quest)) {
    return switch *move {
        case .start(quest): { book.start(progress, tale, quest, changes) };
        case .finish(at): { book.stage_finish(progress, tale, at.quest, at.stage, changes) };
    };
};

// WALKING EVERY BRANCH

/// The quests as a walk keeps them, a fraction of `Progress`, since the stages stand in the book's order without names.
pub const Outline := struct(Quest: type) {
    quests: Keyed(Quest, QuestOutline) = .{};
} requires Quest: Enumeration;

pub const QuestOutline := struct {
    state: QuestState = .inactive;
    was_finished: b8 = false;
    stages: StageState[STAGES_MAX] = meta.zero(StageState[STAGES_MAX]);
    /// A bit a stage that gave, `StageProgress.has_given`.
    given: u16 = 0;
} requires STAGES_MAX <= 16;

pub const Outline.(_[_]) := fn(outline: *Outline($Quest), quest: Quest) -> *QuestOutline {
    return outline.quests[quest];
};

/// Of a progress that `Book.update` has brought up to its book.
const Progress.outline := fn(progress: *Progress($Quest)) -> Outline(Quest) {
    let mut outline: Outline(Quest) = .{};
    for (quest, kept) in outline.quests.walk() {
        let one := progress[quest];
        kept.state = one.state;
        kept.was_finished = one.was_finished;
        for index in 0 .. STAGES_MAX {
            kept.stages[index] = one.stages[index].state;
            if one.stages[index].has_given {
                kept.given = kept.given | (u16.(1) << index);
            }
        }
    }
    return outline;
};

const Book.progress_of := fn(book: *Book($Quest, $T), outline: *Outline(Quest)) -> Progress(Quest) {
    let mut progress: Progress(Quest) = .{};
    for definition in book.quests {
        let one := progress[definition.quest];
        let kept := outline[definition.quest];
        one.state = kept.state;
        one.was_finished = kept.was_finished;
        for index in 0 .. definition.stages.count {
            one.stages[index] = .{
                id = definition.stages[index].id_of(),
                state = kept.stages[index],
                has_given = (kept.given & (u16.(1) << index)) != 0,
            };
        }
    }
    return progress;
};

/// One place of the walk: the quests and the game's state.
pub const Situation := struct(Quest: type, T: type) {
    progress: Outline(Quest);
    tale: T;
};

pub const Situation.update := fn(
    at: *mut Situation($Quest, $T),
    book: *Book(Quest, T),
    changes: *mut list.DynamicArray(QuestChange(Quest)),
) -> Result(void, QuestError(Quest)) {
    let mut progress := book.progress_of(&at.progress);
    let updated := book.update(&mut progress, &mut at.tale, changes);
    at.progress = progress.outline();
    return updated;
};

/// `Book.moves` in this place.
pub const Situation.moves := fn(
    at: *Situation($Quest, $T),
    book: *Book(Quest, T),
    moves: *mut list.DynamicArray($Move),
    $move_of: fn(move: QuestMove(Quest)) -> Move,
) -> Result(void, arena.OutOfMemory) {
    let progress := book.progress_of(&at.progress);
    return book.moves(&progress, &at.tale, moves, move_of);
};

/// One step: a player's with a quest, or something that happens in the game, by its place among the `deeds`.
pub const SituationMove := union(Quest: type) {
    quest: QuestMove(Quest);
    deed: u32;
};

/// What a walk saw of the quests, gathered from the changes each of its steps made, so a stage that opened and finished
/// in one step counts too.
pub const QuestsSeen := struct(Quest: type) {
    finished: Keyed(Quest, b8) = .{};
    opened: Keyed(Quest, b8[STAGES_MAX]) = .{};
    unsettled: ?Quest = .none;
};

pub const QuestsSeen.note := fn(
    seen: *mut QuestsSeen($Quest),
    book: *Book(Quest, $T),
    taken: Result(void, QuestError(Quest)),
    changes: Slice(*QuestChange(Quest)),
) -> Result(void, arena.OutOfMemory) {
    for change in changes {
        if change.kind == .quest_finished {
            *seen.finished[change.quest] = true;
        }
        if change.kind == .stage_opened and let .some(index) := book.get(change.quest).stage_index(change.stage) {
            seen.opened[change.quest][index] = true;
        }
    }
    let .error(failure) := taken else {
        return .value(.{});
    };
    switch failure {
        case .never_settles(quest): {
            if seen.unsettled is .none {
                seen.unsettled = .some(quest);
            }
        };
        case .out_of_memory: { return .error(.out_of_memory); };
        // A walk takes only moves that are allowed.
        case .already_started(_), .not_yet(_), .not_active(_), .unknown_stage(_), .stage_not_open(_): { unreachable; };
    }
};

pub const QuestFindings := struct(Quest: type) {
    /// The quests that no walked way finishes.
    never_finished: Slice(*Quest);
    never_opened: Slice(*struct { quest: Quest; stage: String; });
    /// The first quest met that never came to rest, `QuestError.never_settles`.
    unsettled: ?Quest;
};

pub const QuestsSeen.findings := fn(
    seen: *QuestsSeen($Quest),
    memory: *mut arena.Arena,
    book: *Book(Quest, $T),
) -> Result(QuestFindings(Quest), arena.OutOfMemory) {
    let mut never_finished := list.DynamicArray(Quest).create(memory);
    let mut never_opened := list.DynamicArray(struct { quest: Quest; stage: String; }).create(memory);
    for definition in book.quests {
        let quest := definition.quest;
        let is_finished := *seen.finished[quest];
        if not is_finished {
            _ = never_finished.push(quest)!;
        }
        for index in 0 .. definition.stages.count {
            if not seen.opened[quest][index] {
                _ = never_opened.push(.{ quest, stage = definition.stages[index].name })!;
            }
        }
    }
    return .value(
        .{ never_finished = never_finished.items, never_opened = never_opened.items, unsettled = seen.unsettled },
    );
};

pub const BookExplored := struct(Quest: type, T: type) {
    walk: walks.Explored(Situation(Quest, T), SituationMove(Quest));
    /// Only what was found so far unless `walk.is_complete`.
    quests: QuestFindings(Quest);
};

/// Plays the quests from a new game with `tale` on, in every order of starting them, finishing their stages and
/// `deeds`, the changes the rest of the game may make at any time, a kill or a find. It never fails, stops or abandons
/// a quest, so what only that leads to is not found. A state that counts without a bound never completes the walk. With
/// the dialogues that make those changes, `explore_all` walks both.
pub const Book.explore := fn(
    book: *Book($Quest, $T),
    memory: *mut arena.Arena,
    tale: T,
    deeds: Slice(*T.Change),
    options: walks.ExploreOptions,
) -> Result(BookExplored(Quest, T), arena.OutOfMemory)
requires T: Hashable + Equatable
{
    let mut changes := list.DynamicArray(QuestChange(Quest)).create(memory);
    let mut seen: QuestsSeen(Quest) = .{};
    let mut start: Situation(Quest, T) = .{ progress = .{}, tale };
    let begun := start.update(book, &mut changes);
    seen.note(book, begun, changes.items)!;

    let walk := walks.explore(
        memory,
        start,
        options,
        fn[book, deeds](
            at: *Situation(Quest, T),
            moves: *mut list.DynamicArray(SituationMove(Quest)),
        ) -> Result(void, arena.OutOfMemory) {
            at.moves(book, moves, fn(move) .quest(move))!;
            for deed in 0 .. deeds.count {
                _ = moves.push(.deed(convert.exact(u32, deed)))!;
            }
        },
        fn[book, deeds, mut changes, mut seen](
            at: *mut Situation(Quest, T),
            move: *SituationMove(Quest),
        ) -> Result(void, arena.OutOfMemory) {
            changes.clear();
            let taken := at.take(book, deeds, move, &mut changes);
            seen.note(book, taken, changes.items)!;
        },
    )!;
    return .value(.{ walk, quests = seen.findings(memory, book)! });
};

pub const Situation.take := fn(
    at: *mut Situation($Quest, $T),
    book: *Book(Quest, T),
    deeds: Slice(*T.Change),
    move: *SituationMove(Quest),
    changes: *mut list.DynamicArray(QuestChange(Quest)),
) -> Result(void, QuestError(Quest)) {
    switch *move {
        case .quest(own): {
            let mut progress := book.progress_of(&at.progress);
            let taken := book.take(&mut progress, &mut at.tale, &own, changes);
            at.progress = progress.outline();
            return taken;
        };
        case .deed(deed): {
            at.tale.apply(&deeds[deed]);
            return at.update(book, changes);
        };
    }
};
