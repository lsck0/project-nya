//! Conversations as graphs of nodes over the game's own checks and changes.
//!
//! ```nya
//! const SMITH := dialogue.Dialogue(Tale, Speaker).of(.{ name = "smith", start = "greet", nodes = .{
//!     .{ id = "greet", kind = .line(.{ speaker = .some(.mara), text = "smith.greet", next = "ask" }) },
//!     .{ id = "ask", kind = .choice(.{ options = .{
//!         .{ text = "smith.buy", when = .gold_at_least(5), changes = .{ .pay(5) }, next = "bye" },
//!         .{ text = "smith.leave", next = "bye" },
//!     } }) },
//!     .{ id = "bye", kind = .end },
//! } });
//! let mut talk := SMITH.begin(&mut save.tale);
//! // each tick, into an object opened once with `Talk.KIND`
//! SMITH.show(&talk, object);
//! ```
//!
//! A conversation always stands on a line, a choice or an end. What is between, the changes, the branches and the
//! jumps, runs on its own.
scope talk;

const .{ arena, convert, error, io, list, live, log, math, meta, text } := scope "std";
const condition := scope "engine/rules/condition";
const .{ explain, holds } := scope "engine/rules/subject";
const shown := scope "engine/shown";
const .{ Tale } := scope "engine/story/tale";
const walks := scope "engine/story/explore";

pub const TIMEOUT_MAX: f32 = 600.0;
pub const NODES_MAX: u64 = 256;

pub const Line := struct(Speaker: type) {
    /// `.none` for the narrator.
    speaker: ?Speaker = .none;
    /// A key of the game's texts.
    text: String;
    next: String;
};

pub const Answer := struct(T: type) {
    text: String;
    /// It shows while this holds.
    when: condition.Condition(T.Check) = .always;
    /// What picking it changes.
    changes: Slice(*T.Change) = .{};
    next: String;
};

/// Picks for a player who does not.
pub const Timeout := struct {
    seconds: f32;
    /// Its place among the options. It must always show.
    option: u32;
} requires seconds > 0 and seconds <= TIMEOUT_MAX;

/// Where every option may hide it needs a timeout, or the talk stands there for ever. `Dialogue.explore` finds such a
/// place, and a talk that comes to one says so in the log and in `context.live`.
pub const Choice := struct(T: type, Speaker: type) {
    speaker: ?Speaker = .none;
    /// What is said with it, "" for nothing.
    text: String = "";
    options: Slice(*Answer(T));
    timeout: ?Timeout = .none;
};

pub const NodeKind := union(T: type, Speaker: type) {
    line: Line(Speaker);
    choice: Choice(T, Speaker);
    change: struct { changes: Slice(*T.Change); next: String; };
    branch: struct { when: condition.Condition(T.Check); next: String; otherwise: String; };
    jump: String;
    end;
};

pub const Node := struct(T: type, Speaker: type) {
    /// Its name in the other nodes and in saves.
    id: String;
    kind: NodeKind(T, Speaker);
};

pub const Dialogue := struct(T: type, Speaker: type) {
    name: String;
    start: String;
    nodes: Slice(*Node(T, Speaker));
} requires T: Tale;

pub const DialogueProblem := enum u8 {
    no_nodes;
    too_many_nodes;
    empty_id;
    /// An earlier node has it.
    id_taken;
    /// No node has the name the start, a `next`, an `otherwise` or a jump gives.
    no_such_node;
    /// It goes around over nodes that never wait.
    endless;
    /// Nothing leads to it.
    unreachable_node;
    no_options;
    no_such_option;
    /// The timeout picks one that may not show.
    timeout_hidden;
    /// The condition of this branch or this option nests deeper than `condition.DEPTH_MAX`.
    too_deep;
};

pub const DialogueProblem.format := fn(
    problem: *DialogueProblem,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(
        switch *problem {
            case .no_nodes: { "a dialogue has at least one node" };
            case .too_many_nodes: { "a dialogue has at most 256 nodes" };
            case .empty_id: { "a node needs an id" };
            case .id_taken: { "an earlier node has this id" };
            case .no_such_node: { "no node has this id" };
            case .endless: { "from here it goes around for ever without a line or a choice" };
            case .unreachable_node: { "nothing leads to this node" };
            case .no_options: { "a choice needs options" };
            case .no_such_option: { "the timeout picks an option the choice does not have" };
            case .timeout_hidden: { "the timeout picks an option with a condition, which may not show" };
            case .too_deep: { "its condition nests more than 16 deep" };
        },
    )!;
};

pub const DialogueFault := struct {
    /// The id at fault as it is written there, a view into the dialogue.
    at: String;
    problem: DialogueProblem;
};

pub const DialogueFault.format := fn(
    fault: *DialogueFault,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(f"`{fault.at}`: {fault.problem}")!;
};

/// `source` checked while compiling, a mistake reported at its place in the code or in the `.nc` file.
pub const Dialogue.of := fn($source: Dialogue($T, $Speaker)) -> Dialogue(T, Speaker) {
    switch source.checked() {
        case .value(sound): { return sound; };
        case .error(fault): { meta.fail_at_value(fault.at, f"{fault.problem}"); };
    }
};

/// `dialogue` itself once every node can be reached and every way leads somewhere.
pub const Dialogue.checked := fn(dialogue: Dialogue($T, $Speaker)) -> Result(Dialogue(T, Speaker), DialogueFault) {
    if dialogue.nodes.count == 0 {
        return .error(.{ at = dialogue.name, problem = .no_nodes });
    }
    if dialogue.nodes.count > NODES_MAX {
        return .error(.{ at = dialogue.name, problem = .too_many_nodes });
    }
    let .some(start) := dialogue.find(dialogue.start) else {
        return .error(.{ at = dialogue.start, problem = .no_such_node });
    };
    for index in 0 .. dialogue.nodes.count {
        let node := &dialogue.nodes[index];
        if node.id.count == 0 {
            return .error(.{ at = dialogue.name, problem = .empty_id });
        }
        if dialogue.find(node.id) != .some(index) {
            return .error(.{ at = node.id, problem = .id_taken });
        }
        if let .choice(choice) := node.kind {
            choice_check(node.id, &choice)!;
        }
        if let .branch(branch) := node.kind and branch.when.checked() is .error(_) {
            return .error(.{ at = node.id, problem = .too_deep });
        }
        let mut ways := node.ways();
        while let .some(way) := ways.next() limit none {
            if dialogue.find(way) is .none {
                return .error(.{ at = way, problem = .no_such_node });
            }
        }
    }

    let mut led_to: b8[NODES_MAX] = meta.zero(b8[NODES_MAX]);
    // Each node is put here once, when something first leads to it.
    let mut open: list.Fixed(u64, NODES_MAX) = .{};
    led_to[start] = true;
    let begun := open.push(start);
    assert begun is .value(_);
    while let .some(index) := open.pop() limit iterations NODES_MAX {
        let mut ways := dialogue.nodes[index].ways();
        while let .some(way) := ways.next() limit none {
            if let .some(target) := dialogue.find(way) and not led_to[target] {
                led_to[target] = true;
                let pushed := open.push(target);
                assert pushed is .value(_);
            }
        }
    }
    let mut passing: Passing[NODES_MAX] = meta.zero(Passing[NODES_MAX]);
    for index in 0 .. dialogue.nodes.count {
        let node := &dialogue.nodes[index];
        if not led_to[index] {
            return .error(.{ at = node.id, problem = .unreachable_node });
        }
        if node.waits() {
            continue;
        }
        let mut ways := node.ways();
        while let .some(way) := ways.next() limit iterations PASSING_WAYS_MAX {
            if let .some(target) := dialogue.find(way) {
                passing[index].targets[passing[index].count] = target;
                passing[index].count += 1;
            }
        }
    }
    for index in 0 .. dialogue.nodes.count {
        if let .some(around) := loop_find(passing[..], index) {
            return .error(.{ at = dialogue.nodes[around].id, problem = .endless });
        }
    }
    return .value(dialogue);
};

/// A branch leads to two nodes, a change and a jump to one.
const PASSING_WAYS_MAX: u64 = 2;

const Seen := enum u8 {
    not_yet = 0;
    /// The search came through it and has not left it.
    on_the_way = 1;
    ends = 2;
};

/// Where a node that never waits leads to, nowhere for one that waits.
const Passing := struct {
    targets: u64[PASSING_WAYS_MAX];
    count: u64;
    seen: Seen;
};

/// A node that leads back to itself over nodes that never wait, `.none` when every way from `index` ends. Each node is
/// gone through once, however many lead to it.
const loop_find := fn(passing: Slice(*mut Passing), index: u64) -> ?u64
limit depth NODES_MAX + 1
{
    let node := &mut passing[index];
    if node.seen != .not_yet {
        return if node.seen == .on_the_way { .some(index) } else { .none };
    }
    node.seen = .on_the_way;
    for target in node.targets[0 .. node.count] {
        if let .some(around) := loop_find(passing, *target) {
            return .some(around);
        }
    }
    node.seen = .ends;
    return .none;
};

const choice_check := fn(id: String, choice: *Choice($T, $Speaker)) -> Result(void, DialogueFault) {
    if choice.options.count == 0 {
        return .error(.{ at = id, problem = .no_options });
    }
    for option in choice.options {
        if option.when.checked() is .error(_) {
            return .error(.{ at = option.text, problem = .too_deep });
        }
    }
    if let .some(timeout) := choice.timeout {
        if timeout.option >= choice.options.count {
            return .error(.{ at = id, problem = .no_such_option });
        }
        let option := &choice.options[timeout.option];
        if not (option.when is .always) {
            return .error(.{ at = option.text, problem = .timeout_hidden });
        }
    }
};

const Dialogue.find := fn(dialogue: *Dialogue($T, $Speaker), id: String) -> ?u64 {
    for index in 0 .. dialogue.nodes.count {
        if dialogue.nodes[index].id == id {
            return .some(index);
        }
    }
    return .none;
};

/// `find`, asking the node at `near` and the one after it first: a node mostly leads to the one that follows it, and a
/// talk stands where it stood, so a step costs a compare or two and not a scan.
const Dialogue.find_near := fn(dialogue: *Dialogue($T, $Speaker), id: String, near: u64) -> ?u64 {
    let first := math.min(near, dialogue.nodes.count);
    for index in first .. math.min(first + 2, dialogue.nodes.count) {
        if dialogue.nodes[index].id == id {
            return .some(index);
        }
    }
    return dialogue.find(id);
};

/// Whether a conversation can stand on it.
const Node.waits := fn(node: *Node($T, $Speaker)) -> b8 {
    return node.kind is .line(_) or node.kind is .choice(_) or node.kind is .end;
};

/// The ids a node leads to.
const Ways := struct(T: type, Speaker: type) {
    node: *Node(T, Speaker);
    position: u64 = 0;
};

const Node.ways := fn(node: *Node($T, $Speaker)) -> Ways(T, Speaker) {
    return .{ node };
};

const Ways.next := fn(ways: *mut Ways($T, $Speaker)) -> ?String {
    let position := ways.position;
    ways.position += 1;
    return switch ways.node.kind {
        case .line(line): { if position == 0 { .some(line.next) } else { .none } };
        case .choice(choice): {
            if position < choice.options.count { .some(choice.options[position].next) } else { .none }
        };
        case .change(change): { if position == 0 { .some(change.next) } else { .none } };
        case .branch(branch): {
            if position == 0 {
                .some(branch.next)
            } else if position == 1 {
                .some(branch.otherwise)
            } else {
                .none
            }
        };
        case .jump(target): { if position == 0 { .some(target) } else { .none } };
        case .end: { .none };
    };
};

// TALKING

/// Where one conversation stands, plain values for a saved game. The names keep it across an edit of the dialogue. They
/// are the dialogue's own, so one read into an arena has to outlive every copy of this, a rewind's among them.
pub const TalkPlace := struct {
    dialogue: String = "";
    node: String = "";
    /// How long it has stood there, for a choice that does not wait for ever.
    seconds: f32 = 0.0;
} requires seconds >= 0;

const STOPS: u64 = 0;
const PICKS: u64 = 1;
const HERE: u64 = 2;
const REFUSED: u64 = 3;
const LINE: u64 = 0;
const CHOICE: u64 = 1;
const ENDED: u64 = 2;
const STUCK: u64 = 3;
const GONE: u64 = 4;
const DIALOGUE: u64 = 0;
const NODE: u64 = 1;

/// One conversation, plain values. Save `at`; the counts are this run's.
pub const Talk := struct {
    at: TalkPlace = .{};
    /// Where `at.node` stood among the dialogue's nodes when the talk came there. Only a hint: it is asked first, and a
    /// dialogue edited since is searched for the node as before.
    node_index: u32 = 0;
    /// How many nodes it stood on.
    stops: u32 = 0;
    picks: u32 = 0;
    /// How many steps it refused, each with its reason in the log.
    refused: u32 = 0;
    /// Whether none of the options showed when it came to this choice, which has no timeout. It is not asked again while
    /// the talk stands there, also when the tale changes.
    is_stuck: b8 = false;
};

/// What `context.live` shows of it, see `Dialogue.show`.
pub const Talk.KIND: live.Kind = .{
    name = "dialogue talk",
    numbers = .{
        .{ name = "lines and choices" },
        .{ name = "options picked" },
        .{ name = "time on this choice", unit = .nanoseconds, bound = .overwrites },
        .{ name = "steps refused" },
    },
    states = .{ "line", "choice", "ended", "no option shows", "node gone" },
    texts = .{ "dialogue", "node" },
};

pub const TalkError := union {
    /// The talk is of the dialogue with this name.
    other_dialogue: String;
    /// An edit took the node away since.
    node_gone: String;
    /// An edit made it a change, a branch or a jump, which nobody stands on.
    node_passes: String;
    /// `next` leaves a line, and `pick` a choice.
    not_a_line: String;
    not_a_choice: String;
    no_such_option: u32;
    /// Its condition does not hold; `Dialogue.offers` says which part.
    option_hidden: u32;
};

pub const TalkError.format := fn(
    failure: *TalkError,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *failure {
        case .other_dialogue(name): { out.write(f"the talk is of the dialogue `{name}`")!; };
        case .node_gone(id): { out.write(f"the dialogue has no node `{id}` to stand on any more")!; };
        case .node_passes(id): { out.write(f"nobody stands on the node `{id}` any more, it only leads on")!; };
        case .not_a_line(id): { out.write(f"the talk stands on `{id}`, which is no line to go on from")!; };
        case .not_a_choice(id): { out.write(f"the talk stands on `{id}`, which offers nothing to pick")!; };
        case .no_such_option(option): { out.write(f"the choice has no option {option}")!; };
        case .option_hidden(option): { out.write(f"option {option} does not show now")!; };
    }
};

/// Starts a conversation, on the first node that waits.
pub const Dialogue.begin := fn(dialogue: *Dialogue($T, $Speaker), tale: *mut T) -> Talk {
    @trace("dialogue.begin") {
        let mut talk: Talk = .{};
        dialogue.stand(&mut talk, tale, dialogue.run(tale, dialogue.start, 0));
        return talk;
    }
};

const Dialogue.stand := fn(dialogue: *Dialogue($T, $Speaker), talk: *mut Talk, tale: *T, landing: Landing) {
    log.debug("a talk went on", .{ dialogue = dialogue.name, from = talk.at.node, to = landing.at.node });
    talk.at = landing.at;
    talk.node_index = landing.index;
    talk.stops = math.add_saturate(talk.stops, 1);
    // The landing is on a node that waits, so it is a choice or it is not.
    talk.is_stuck = if let .choice(choice) := dialogue.nodes[landing.index].kind {
        choice.timeout is .none and not any_shown(&choice, tale)
    } else {
        false
    };
    if talk.is_stuck {
        log.warn(
            "a talk stands on a choice none of whose options shows",
            .{ dialogue = dialogue.name, node = landing.at.node },
        );
    }
};

/// Writes the talk into `object` for `context.live`. Whoever holds the talk opens the object with `Talk.KIND` and
/// closes it. The state is "node gone" after a reload that took the talk's node away, until the talk is resumed or
/// begun again. The names of the dialogue the talk was made from have to live until then.
pub const Dialogue.show := fn(dialogue: *Dialogue($T, $Speaker), talk: *Talk, object: live.Object) {
    context.live.set(object, STOPS, talk.stops);
    context.live.set(object, PICKS, talk.picks);
    context.live.set(object, HERE, shown.nanoseconds(f64.(talk.at.seconds)));
    context.live.set(object, REFUSED, talk.refused);
    context.live.text_set(object, DIALOGUE, talk.at.dialogue);
    context.live.text_set(object, NODE, talk.at.node);
    let .value(node) := dialogue.node(talk) else {
        context.live.state_set(object, GONE);
        return;
    };
    let mut seconds_max: f32 = 0.0;
    let mut state := LINE;
    if let .choice(choice) := node.kind {
        state = if talk.is_stuck { STUCK } else { CHOICE };
        if let .some(timeout) := choice.timeout {
            seconds_max = timeout.seconds;
        }
    } else if node.kind is .end {
        state = ENDED;
    }
    context.live.state_set(object, state);
    // 0 for one that waits as long as the player likes.
    context.live.capacity_set(object, HERE, shown.nanoseconds(f64.(seconds_max)));
};

/// Counts and logs what a talk refused, and gives it back.
const Talk.refuse := fn(talk: *mut Talk, failure: TalkError) -> TalkError {
    talk.refused = math.add_saturate(talk.refused, 1);
    log.warn("a talk refused a step", .{ dialogue = talk.at.dialogue, node = talk.at.node, failure });
    return failure;
};

/// Where a step ended: the node that waits, by its place and by its index among the dialogue's nodes.
const Landing := struct {
    at: TalkPlace;
    index: u32;
};

/// Goes from `id` on over changes, branches and jumps to the next node that waits. `checked` saw that there is one.
/// `near` is where the node `id` is likely to stand, see `find_near`.
const Dialogue.run := fn(dialogue: *Dialogue($T, $Speaker), tale: *mut T, id: String, near: u64) -> Landing {
    let mut at := id;
    let mut hint := near;
    loop limit iterations NODES_MAX + 1 {
        let .some(index) := dialogue.find_near(at, hint) else {
            // `checked` found every target.
            unreachable;
        };
        hint = index;
        switch dialogue.nodes[index].kind {
            case .line(_), .choice(_), .end: {
                let node := dialogue.nodes[index].id;
                return .{ at = .{ dialogue = dialogue.name, node }, index = convert.exact(u32, index) };
            };
            case .change(change): {
                for one in change.changes {
                    tale.apply(one);
                }
                at = change.next;
            };
            case .branch(branch): { at = if holds(&branch.when, tale) { branch.next } else { branch.otherwise }; };
            case .jump(target): { at = target; };
        }
    }
};

/// The node the talk stands on.
pub const Dialogue.node := fn(dialogue: *Dialogue($T, $Speaker), talk: *Talk) -> Result(*Node(T, Speaker), TalkError) {
    return dialogue.stop(&talk.at, u64.(talk.node_index));
};

const Dialogue.stop := fn(
    dialogue: *Dialogue($T, $Speaker),
    at: *TalkPlace,
    near: u64,
) -> Result(*Node(T, Speaker), TalkError) {
    let index := dialogue.stop_index(at, near)!;
    return .value(&dialogue.nodes[index]);
};

/// The index of the node a place stands on, which has to wait. `near` is where it stood, see `find_near`.
const Dialogue.stop_index := fn(
    dialogue: *Dialogue($T, $Speaker),
    at: *TalkPlace,
    near: u64,
) -> Result(u64, TalkError) {
    if at.dialogue != dialogue.name {
        return .error(.other_dialogue(at.dialogue));
    }
    let index := dialogue.find_near(at.node, near).or_error(.node_gone(at.node))!;
    return if dialogue.nodes[index].waits() { .value(index) } else { .error(.node_passes(at.node)) };
};

pub const Dialogue.is_over := fn(dialogue: *Dialogue($T, $Speaker), talk: *Talk) -> Result(b8, TalkError) {
    return .value(dialogue.node(talk)!.kind is .end);
};

/// Goes on from a line.
pub const Dialogue.next := fn(
    dialogue: *Dialogue($T, $Speaker),
    talk: *mut Talk,
    tale: *mut T,
) -> Result(void, TalkError) {
    @trace("dialogue.next") {
        switch dialogue.line_take(&talk.at, tale, u64.(talk.node_index)) {
            case .value(landing): { dialogue.stand(talk, tale, landing); };
            case .error(failure): { return .error(talk.refuse(failure)); };
        }
    }
};

const Dialogue.line_take := fn(
    dialogue: *Dialogue($T, $Speaker),
    at: *TalkPlace,
    tale: *mut T,
    near: u64,
) -> Result(Landing, TalkError) {
    let index := dialogue.stop_index(at, near)!;
    let .line(line) := dialogue.nodes[index].kind else {
        return .error(.not_a_line(at.node));
    };
    return .value(dialogue.run(tale, line.next, index));
};

/// A talk from a save, or from before the dialogue was reloaded, standing on this dialogue's own node again. The names
/// it came with may go afterwards, but not those in an error, which are the save's own. The error says why nothing
/// could be kept; `begin` starts over.
pub const Dialogue.resume := fn(dialogue: *Dialogue($T, $Speaker), saved: *TalkPlace) -> Result(Talk, TalkError) {
    switch dialogue.stop_index(saved, 0) {
        case .value(index): {
            let node := &dialogue.nodes[index];
            // At its time or past it only a damaged save stands, or one from before the time was made shorter. Picked
            // at once, the player would never see the choice.
            let is_past := if let .choice(choice) := node.kind and let .some(timeout) := choice.timeout {
                saved.seconds >= timeout.seconds
            } else {
                not math.is_finite(saved.seconds)
            };
            if is_past {
                log.warn(
                    "a choice's time starts over",
                    .{ dialogue = dialogue.name, node = node.id, was = saved.seconds },
                );
            }
            let seconds := if is_past { 0.0 } else { saved.seconds };
            log.info("a talk was kept", .{ dialogue = dialogue.name, node = node.id, seconds });
            return .value(
                .{
                    at = .{ dialogue = dialogue.name, node = node.id, seconds },
                    node_index = convert.exact(u32, index),
                    stops = 1,
                },
            );
        };
        case .error(failure): {
            log.warn("a talk was dropped", .{ dialogue = saved.dialogue, node = saved.node, why = failure });
            return .error(failure);
        };
    }
};

/// Picks an option by its place among all of the choice's.
pub const Dialogue.pick := fn(
    dialogue: *Dialogue($T, $Speaker),
    talk: *mut Talk,
    tale: *mut T,
    option: u32,
) -> Result(void, TalkError) {
    @trace("dialogue.pick") {
        switch dialogue.option_take(&talk.at, tale, option, u64.(talk.node_index)) {
            case .value(landing): {
                log.debug("an option was picked", .{ dialogue = dialogue.name, node = talk.at.node, option });
                talk.picks = math.add_saturate(talk.picks, 1);
                dialogue.stand(talk, tale, landing);
            };
            case .error(failure): { return .error(talk.refuse(failure)); };
        }
    }
};

const Dialogue.option_take := fn(
    dialogue: *Dialogue($T, $Speaker),
    at: *TalkPlace,
    tale: *mut T,
    option: u32,
    near: u64,
) -> Result(Landing, TalkError) {
    let index := dialogue.stop_index(at, near)!;
    let .choice(choice) := dialogue.nodes[index].kind else {
        return .error(.not_a_choice(at.node));
    };
    if option >= choice.options.count {
        return .error(.no_such_option(option));
    }
    let picked := &choice.options[option];
    if not holds(&picked.when, tale) {
        return .error(.option_hidden(option));
    }
    for change in picked.changes {
        tale.apply(change);
    }
    return .value(dialogue.run(tale, picked.next, index));
};

/// Counts the time on a choice, and picks its default once it is up. The option picked, `.none` while there is time or
/// no need for any.
pub const Dialogue.tick := fn(
    dialogue: *Dialogue($T, $Speaker),
    talk: *mut Talk,
    tale: *mut T,
    seconds: f32,
) -> Result(?u32, TalkError)
requires seconds >= 0
{
    let .choice(choice) := dialogue.node(talk)!.kind else {
        return .value(.none);
    };
    let .some(timeout) := choice.timeout else {
        return .value(.none);
    };
    talk.at.seconds += seconds;
    if talk.at.seconds < timeout.seconds {
        return .value(.none);
    }
    dialogue.pick(talk, tale, timeout.option)!;
    return .value(.some(timeout.option));
};

/// One option of the choice the talk stands on, hidden ones included, with the reason.
pub const Offer := struct(T: type) {
    option: u32;
    text: String;
    is_shown: b8;
    reasons: Slice(*condition.Line(T.Check));
};

/// Empty on a line or an end.
pub const Dialogue.offers := fn(
    dialogue: *Dialogue($T, $Speaker),
    memory: *mut arena.Arena,
    talk: *Talk,
    tale: *T,
) -> Result(Slice(*Offer(T)), union { talk: TalkError; out_of_memory; }) {
    let node := switch dialogue.node(talk) {
        case .value(found): { found };
        case .error(failure): {
            return .error(.talk(failure));
        };
    };
    let .choice(choice) := node.kind else {
        return .value(.{});
    };
    let offers := memory.push_uninitialized(Offer(T), choice.options.count)!;
    for index in 0 .. offers.count {
        let option := &choice.options[index];
        let reasons := explain(memory, &option.when, tale)!;
        offers[index] = .{
            option = convert.exact(u32, index),
            text = option.text,
            // The first line is the whole condition, which `explain` answers as `holds` does.
            is_shown = reasons[0].holds,
            reasons,
        };
    }
    return .value(offers);
};

// WALKING EVERY BRANCH

/// What a player does next.
pub const TalkMove := union {
    next;
    pick: u32;
};

/// One place of the walk: a node by its index, and the game's state there.
pub const Stand := struct(T: type) {
    node: u32;
    tale: T;
};

/// What a walk found in one dialogue. Only what it found so far where it is not complete.
pub const TalkFindings := struct {
    dialogue: String;
    /// The nodes no way of playing reaches, though the graph leads there, by their ids.
    unreached: Slice(*String);
    /// The options that never show.
    never_shown: Slice(*struct { node: String; option: u32; });
    /// The visits that stand on a choice none of whose options shows, from which `walk.way` tells how to get there.
    stuck: Slice(*u32);
    /// The visits that stand on an end.
    ended: Slice(*u32);
};

pub const TalkExplored := struct(T: type) {
    walk: walks.Explored(Stand(T), TalkMove);
    found: TalkFindings;
};

/// Plays every way through the dialogue from `tale` on, which the checks and changes of the game decide.
pub const Dialogue.explore := fn(
    dialogue: *Dialogue($T, $Speaker),
    memory: *mut arena.Arena,
    tale: T,
    options: walks.ExploreOptions,
) -> Result(TalkExplored(T), arena.OutOfMemory)
requires T: Hashable + Equatable
{
    let mut start: Stand(T) = .{ node = 0, tale };
    start.node = dialogue.enter(&mut start.tale);
    let walk := walks.explore(
        memory,
        start,
        options,
        fn[dialogue](stand: *Stand(T), moves: *mut list.DynamicArray(TalkMove)) dialogue.moves(
            stand.node,
            &stand.tale,
            moves,
            fn(move) move,
        ),
        fn[dialogue](stand: *mut Stand(T), move: *TalkMove) -> Result(void, arena.OutOfMemory) {
            stand.node = dialogue.take(stand.node, &mut stand.tale, move);
        },
    )!;
    let found := dialogue.findings(
        memory,
        walk.visits,
        fn(state: *Stand(T)) .some(state.node),
        fn(state: *Stand(T)) &state.tale,
    )!;
    return .value(.{ walk, found });
};

/// What the visits of a walk say about this dialogue, `node_of` the node a state stands on and `.none` outside it.
pub const Dialogue.findings := fn(
    dialogue: *Dialogue($T, $Speaker),
    memory: *mut arena.Arena,
    visits: Slice(*walks.Visit($State, $Move)),
    $node_of: fn(state: *State) -> ?u32,
    $tale_of: fn(state: *State) -> *T,
) -> Result(TalkFindings, arena.OutOfMemory) {
    return dialogue.findings_over(memory, visits, .{}, true, node_of, tale_of);
};

/// `findings` of only the visits at these places in `visits`, ascending, which a walk of many dialogues sorts out once
/// for all of them, so that no dialogue goes through the visits of the others.
pub const Dialogue.findings_among := fn(
    dialogue: *Dialogue($T, $Speaker),
    memory: *mut arena.Arena,
    visits: Slice(*walks.Visit($State, $Move)),
    among: Slice(*u32),
    $node_of: fn(state: *State) -> ?u32,
    $tale_of: fn(state: *State) -> *T,
) -> Result(TalkFindings, arena.OutOfMemory) {
    return dialogue.findings_over(memory, visits, among, false, node_of, tale_of);
};

const Dialogue.findings_over := fn(
    dialogue: *Dialogue($T, $Speaker),
    memory: *mut arena.Arena,
    visits: Slice(*walks.Visit($State, $Move)),
    among: Slice(*u32),
    is_every: b8,
    $node_of: fn(state: *State) -> ?u32,
    $tale_of: fn(state: *State) -> *T,
) -> Result(TalkFindings, arena.OutOfMemory) {
    let mut was_reached: b8[NODES_MAX] = meta.zero(b8[NODES_MAX]);
    // Whether an option showed anywhere, by its node's first slot and its place among the node's options.
    let mut option_firsts: u64[NODES_MAX] = meta.zero(u64[NODES_MAX]);
    let mut options_count: u64 = 0;
    for index in 0 .. dialogue.nodes.count {
        option_firsts[index] = options_count;
        if let .choice(choice) := dialogue.nodes[index].kind {
            options_count += choice.options.count;
        }
    }
    let was_shown := memory.push_slice(b8, options_count)!;
    let mut never_shown := list.DynamicArray(struct { node: String; option: u32; }).create(memory);
    let mut unreached := list.DynamicArray(String).create(memory);
    let mut stuck := list.DynamicArray(u32).create(memory);
    let mut ended := list.DynamicArray(u32).create(memory);
    // One pass over the visits does all of it: an option is asked only until it has shown once.
    let visited_count := if is_every { visits.count } else { among.count };
    for turn in 0 .. visited_count {
        let index := if is_every { convert.exact(u32, turn) } else { among[turn] };
        let state := &visits[index].state;
        let .some(position) := node_of(state) else {
            continue;
        };
        was_reached[position] = true;
        let node := &dialogue.nodes[position];
        if node.kind is .end {
            _ = ended.push(index)!;
        }
        let .choice(choice) := node.kind else {
            continue;
        };
        let tale := tale_of(state);
        if not any_shown(&choice, tale) {
            _ = stuck.push(index)!;
        }
        for option in 0 .. choice.options.count {
            let slot := option_firsts[position] + option;
            if not was_shown[slot] and holds(&choice.options[option].when, tale) {
                was_shown[slot] = true;
            }
        }
    }
    for index in 0 .. dialogue.nodes.count {
        let node := &dialogue.nodes[index];
        // The nodes between are run and never stood on, so only the others can be told apart.
        if node.waits() and not was_reached[index] {
            _ = unreached.push(node.id)!;
            continue;
        }
        let .choice(choice) := node.kind else {
            continue;
        };
        for option in 0 .. choice.options.count {
            if not was_shown[option_firsts[index] + option] {
                _ = never_shown.push(.{ node = node.id, option = convert.exact(u32, option) })!;
            }
        }
    }
    return .value(
        .{
            dialogue = dialogue.name,
            unreached = unreached.items,
            never_shown = never_shown.items,
            stuck = stuck.items,
            ended = ended.items,
        },
    );
};

const any_shown := fn(choice: *Choice($T, $Speaker), tale: *T) -> b8 {
    for option in choice.options {
        if holds(&option.when, tale) {
            return true;
        }
    }
    return false;
};

/// Begins the dialogue in a walk, where nothing is listed or logged, and returns the node it stands on.
pub const Dialogue.enter := fn(dialogue: *Dialogue($T, $Speaker), tale: *mut T) -> u32 {
    return dialogue.run(tale, dialogue.start, 0).index;
};

/// Appends what a player can do on a node, as the walk's own moves.
pub const Dialogue.moves := fn(
    dialogue: *Dialogue($T, $Speaker),
    node: u32,
    tale: *T,
    moves: *mut list.DynamicArray($Move),
    $move_of: fn(move: TalkMove) -> Move,
) -> Result(void, arena.OutOfMemory) {
    switch dialogue.nodes[node].kind {
        case .line(_): { _ = moves.push(move_of(.next))!; };
        case .choice(choice): {
            for option in 0 .. choice.options.count {
                if holds(&choice.options[option].when, tale) {
                    _ = moves.push(move_of(.pick(convert.exact(u32, option))))!;
                }
            }
        };
        case .change(_), .branch(_), .jump(_), .end: {};
    }
};

/// Does one of `moves` on a node, and returns the one it leads to.
pub const Dialogue.take := fn(dialogue: *Dialogue($T, $Speaker), node: u32, tale: *mut T, move: *TalkMove) -> u32 {
    let at: TalkPlace = .{ dialogue = dialogue.name, node = dialogue.nodes[node].id };
    let taken := switch *move {
        case .next: { dialogue.line_take(&at, tale, u64.(node)) };
        case .pick(option): { dialogue.option_take(&at, tale, option, u64.(node)) };
    };
    let .value(stands) := taken else {
        // `moves` gives only what the node allows.
        unreachable;
    };
    return stands.index;
};
