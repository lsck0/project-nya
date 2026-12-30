//! Text whose direction changes on one line: the Unicode Bidirectional Algorithm, UAX #9 at Unicode 16.0, through rule
//! L2. It gives the level of every character, the runs a shaper takes one at a time from left to right, and where a
//! caret stands and steps among them. Breaking lines and mirroring glyphs are the shaper's.
//!
//! A level is even where text runs to the right and odd where it runs to the left. Offsets are bytes, as everywhere text
//! is edited.
scope bidi;

const convert := scope "std/convert";
const iter := scope "std/iter";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const .{ BRACKETS, CLASS_RANGES } := scope "std/text/bidi_table";

/// What one line is resolved over. The rest of a longer one is one run at the level of its paragraph.
pub const CHARACTERS_MAX: u64 = 1024;
/// In a line of more, everything from the last of them on is one run at the level of its paragraph: no text is lost,
/// though that part is drawn in the order it is stored.
pub const RUNS_MAX: u64 = 32;

/// Rule BD2.
const DEPTH_MAX: u8 = 125;
/// Rule BD16 gives up on the rest of a sequence past this many open brackets.
const BRACKET_DEPTH_MAX: u64 = 63;
/// No lower byte opens a character that runs to the left.
const RIGHT_TO_LEFT_LEAD_MIN: u8 = 0xD6;

/// Bidi_Class of the Unicode character database.
pub const Class := enum u8 {
    left;
    right;
    arabic_letter;
    european_number;
    european_separator;
    european_terminator;
    arabic_number;
    common_separator;
    nonspacing_mark;
    boundary_neutral;
    paragraph_separator;
    segment_separator;
    white_space;
    other_neutral;
    left_embedding;
    left_override;
    right_embedding;
    right_override;
    pop_embedding;
    left_isolate;
    right_isolate;
    first_strong_isolate;
    pop_isolate;
};

pub const ClassRange := struct {
    first: u32;
    last: u32;
    class: Class;
};

pub const Bracket := struct {
    character: u32;
    pair: u32;
    is_opening: b8;
};

/// Of a paragraph. `automatic` takes that of its first letter that has one, and left to right without any.
pub const Direction := enum u8 {
    automatic;
    left_to_right;
    right_to_left;
};

pub const Run := struct {
    offset: u64;
    count: u64;
    level: u8;
};

pub const Run.is_leftward := fn(run: *Run) -> b8 {
    return run.level % 2 == 1;
};

pub const Run.end := fn(run: *Run) -> u64 {
    return run.offset + run.count;
};

pub const Runs := list.Fixed(Run, RUNS_MAX);

/// A place a caret can stand at, and the run it is drawn in: from that run's left edge by the width of what is before
/// `offset` in the run, or in one running left from its right edge.
pub const Caret := struct {
    offset: u64;
    run: u64;
};

/// The walk of `carets_of`. It holds only the places where runs meet, so a line may be of any length.
pub const Carets := struct {
    value: String;
    runs: Runs;
    /// The place at the left edge of each run and the one after the last, `.none` where no offset is left for it.
    edges: ?Caret[RUNS_MAX + 1] = .{};
    /// The run the walk is in, and the offset it gave last, `.none` before that run's left edge.
    run: u64 = 0;
    offset: ?u64 = .none;
};

pub const Carets.Item := Caret;

pub const Levels := struct {
    levels: u8[CHARACTERS_MAX] = .{};
    count: u64 = 0;
    paragraph: u8 = 0;
};

pub const class_of := fn(character: u32) -> Class {
    let mut low: u64 = 0;
    let mut high := CLASS_RANGES.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        let range := &CLASS_RANGES[middle];
        if character < range.first {
            high = middle;
        } else if character > range.last {
            low = middle + 1;
        } else {
            return range.class;
        }
    }
    return .left;
};

/// Rule X9.
pub const Class.is_removed := fn(class: Class) -> b8 {
    return switch class {
        case .right_embedding, .left_embedding, .right_override, .left_override: { true };
        case .pop_embedding, .boundary_neutral: { true };
        case _: { false };
    };
};

const Class.is_isolate := fn(class: Class) -> b8 {
    return class == .left_isolate or class == .right_isolate or class == .first_strong_isolate;
};

const Class.is_neutral := fn(class: Class) -> b8 {
    return switch class {
        case .paragraph_separator, .segment_separator, .white_space, .other_neutral, .pop_isolate: { true };
        case _: { class.is_isolate() };
    };
};

/// `other_neutral` for one that says nothing.
const Class.strong := fn(class: Class) -> Class {
    return switch class {
        case .left: { .left };
        case .right, .arabic_letter, .european_number, .arabic_number: { .right };
        case _: { .other_neutral };
    };
};

const direction_of := fn(level: u8) -> Class {
    return if level % 2 == 1 { .right } else { .left };
};

const bracket_of := fn(character: u32) -> ?Bracket {
    let mut low: u64 = 0;
    let mut high := BRACKETS.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        if BRACKETS[middle].character == character {
            return .some(BRACKETS[middle]);
        }
        if BRACKETS[middle].character < character {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return .none;
};

/// The two angle brackets that are canonically the CJK ones, which rule BD16 pairs them with.
const bracket_canonical := fn(character: u32) -> u32 {
    return switch character {
        case 0x2329: { 0x3008 };
        case 0x232A: { 0x3009 };
        case _: { character };
    };
};

const Line := struct {
    characters: Slice(*u32);
    paragraph: u8 = 0;
    /// Of the arrays that follow, all but `resolved` hold nothing from `characters.count` on, and each is written below
    /// that before the rule that reads it runs.
    initial: Class[CHARACTERS_MAX] = .{};
    /// What the rules made of them.
    classes: Class[CHARACTERS_MAX] = .{};
    /// Of the rules X1 to X8. Every sequence reads those of its neighbours, so the resolved ones are kept apart.
    explicit: u8[CHARACTERS_MAX] = .{};
    resolved: u8[CHARACTERS_MAX] = .{};
    /// The other end of an isolate.
    partners: ?u16[CHARACTERS_MAX] = .{};
    /// The run each character that rule X9 keeps stands in.
    run_of: u16[CHARACTERS_MAX] = .{};
};

/// Resolves the characters of one line through rule L1. One that rule X9 removes takes the level of the one before it,
/// so it splits no run.
pub const levels_of := fn(characters: Slice(*u32), direction: Direction) -> Levels
requires characters.count <= CHARACTERS_MAX
{
    let count := characters.count;
    let mut line: Line = .{ characters };
    for index in 0 .. count {
        line.initial[index] = class_of(characters[index]);
        line.classes[index] = line.initial[index];
    }
    line.isolates_match();
    line.paragraph = switch direction {
        case .left_to_right: { 0 };
        case .right_to_left: { 1 };
        case .automatic: { line.paragraph_level(0 .. count) };
    };
    line.explicit_resolve();
    line.sequences_resolve();

    let mut levels: Levels = .{ count, paragraph = line.paragraph };
    for index in 0 .. count {
        if line.initial[index].is_removed() {
            line.resolved[index] = if index > 0 { line.resolved[index - 1] } else { line.paragraph };
        }
    }
    line.white_space_reset();
    for index in 0 .. count {
        levels.levels[index] = line.resolved[index];
    }
    return levels;
};

/// Rules P2 and P3. What an isolate holds does not speak for the text around it.
const Line.paragraph_level := fn(line: *Line, range: Range(u64)) -> u8 {
    let mut index := range.start;
    while index < range.end limit iterations CHARACTERS_MAX + 1 {
        let class := line.initial[index];
        if class == .left {
            return 0;
        }
        if class == .right or class == .arabic_letter {
            return 1;
        }
        if class.is_isolate() {
            let .some(partner) := line.partners[index] else {
                return 0;
            };
            index = u64.(partner);
        }
        index += 1;
    }
    return 0;
};

const Line.isolates_match := fn(line: *mut Line) {
    let mut open: list.Fixed(u16, CHARACTERS_MAX) = .{};
    for index in 0 .. line.characters.count {
        line.partners[index] = .none;
    }
    for index in 0 .. line.characters.count {
        let class := line.initial[index];
        if class.is_isolate() {
            push(&mut open, convert.exact(u16, index));
        } else if class == .pop_isolate {
            if let .some(initiator) := open.pop() {
                line.partners[u64.(initiator)] = .some(convert.exact(u16, index));
                line.partners[index] = .some(initiator);
            }
        } else if class == .paragraph_separator {
            open.clear();
        }
    }
};

const push := fn(items: *mut list.Fixed($T, $capacity), item: T) {
    let is_kept := items.push(item) is .value(_);
    assert is_kept;
};

const Status := struct {
    level: u8;
    /// `other_neutral` for none.
    override: Class = .other_neutral;
    is_isolate: b8 = false;
};

const level_next := fn(level: u8, is_leftward: b8) -> u8 {
    return if is_leftward == (level % 2 == 0) { level + 1 } else { level + 2 };
};

/// Rules X1 to X8.
const Line.explicit_resolve := fn(line: *mut Line) {
    // The paragraph's own, and an isolate over the deepest embedding.
    let mut stack: list.Fixed(Status, u64.(DEPTH_MAX) + 2) = .{};
    push(&mut stack, .{ level = line.paragraph });
    let mut isolates_over: u64 = 0;
    let mut embeddings_over: u64 = 0;
    let mut isolates_open: u64 = 0;

    for index in 0 .. line.characters.count {
        let class := line.initial[index];
        let last := stack[stack.count - 1];
        let has_room := isolates_over == 0 and embeddings_over == 0;
        line.explicit[index] = last.level;
        switch class {
            case .right_embedding, .left_embedding, .right_override, .left_override: {
                let is_leftward := class == .right_embedding or class == .right_override;
                let level := level_next(last.level, is_leftward);
                if level <= DEPTH_MAX and has_room {
                    push(
                        &mut stack,
                        .{
                            level,
                            override = if class == .right_override {
                                .right
                            } else if class == .left_override {
                                .left
                            } else {
                                .other_neutral
                            },
                        },
                    );
                    line.explicit[index] = level;
                } else if isolates_over == 0 {
                    embeddings_over += 1;
                }
            };
            case .right_isolate, .left_isolate, .first_strong_isolate: {
                if last.override != .other_neutral {
                    line.classes[index] = last.override;
                }
                let end := if let .some(partner) := line.partners[index] {
                    u64.(partner)
                } else {
                    line.characters.count
                };
                let is_leftward := class == .right_isolate
                    or (class == .first_strong_isolate and line.paragraph_level(index + 1 .. end) == 1);
                let level := level_next(last.level, is_leftward);
                if level <= DEPTH_MAX and has_room {
                    isolates_open += 1;
                    push(&mut stack, .{ level, is_isolate = true });
                } else {
                    isolates_over += 1;
                }
            };
            case .pop_isolate: {
                if isolates_over > 0 {
                    isolates_over -= 1;
                } else if isolates_open > 0 {
                    embeddings_over = 0;
                    while not stack[stack.count - 1].is_isolate limit iterations CHARACTERS_MAX + 1 {
                        stack.truncate(stack.count - 1);
                    }
                    stack.truncate(stack.count - 1);
                    isolates_open -= 1;
                }
                let around := stack[stack.count - 1];
                line.explicit[index] = around.level;
                if around.override != .other_neutral {
                    line.classes[index] = around.override;
                }
            };
            case .pop_embedding: {
                if isolates_over == 0 and embeddings_over > 0 {
                    embeddings_over -= 1;
                } else if isolates_over == 0 and not last.is_isolate and stack.count >= 2 {
                    stack.truncate(stack.count - 1);
                }
            };
            case .paragraph_separator: {
                line.explicit[index] = line.paragraph;
            };
            case .boundary_neutral: {};
            case _: {
                if last.override != .other_neutral {
                    line.classes[index] = last.override;
                }
            };
        }
    }
};

/// Rule X10 and BD13: the runs of one level, joined over the isolates between them.
const Line.sequences_resolve := fn(line: *mut Line) {
    let mut starts := meta.unwritten(u16[CHARACTERS_MAX]);
    let mut lasts := meta.unwritten(u16[CHARACTERS_MAX]);
    let mut run_count: u64 = 0;
    for index in 0 .. line.characters.count {
        if line.initial[index].is_removed() {
            continue;
        }
        if run_count == 0 or line.explicit[index] != line.explicit[u64.(lasts[run_count - 1])] {
            starts[run_count] = convert.exact(u16, index);
            run_count += 1;
        }
        lasts[run_count - 1] = convert.exact(u16, index);
        line.run_of[index] = convert.exact(u16, run_count - 1);
    }

    for first in 0 .. run_count {
        // One that a matched pop opens belongs to the sequence of its isolate.
        let start := u64.(starts[first]);
        if line.initial[start] == .pop_isolate and line.partners[start] is .some(_) {
            continue;
        }
        let mut sequence: list.Fixed(u16, CHARACTERS_MAX) = .{};
        let mut run := first;
        loop limit iterations CHARACTERS_MAX {
            for index in u64.(starts[run]) ..= u64.(lasts[run]) {
                if not line.initial[index].is_removed() {
                    push(&mut sequence, convert.exact(u16, index));
                }
            }
            let last := u64.(lasts[run]);
            if not line.initial[last].is_isolate() {
                break;
            }
            let .some(partner) := line.partners[last] else {
                break;
            };
            run = u64.(line.run_of[u64.(partner)]);
        }
        line.sequence_resolve(sequence.view());
    }
};

const Line.sequence_resolve := fn(line: *mut Line, sequence: Slice(*u16)) {
    let count := sequence.count;
    let first := u64.(sequence[0]);
    let last := u64.(sequence[count - 1]);
    let level := line.explicit[first];

    // The edges take the higher of this level and the one across them.
    let mut level_before := line.paragraph;
    let mut before_index := first;
    while before_index > 0 limit iterations CHARACTERS_MAX + 1 {
        before_index -= 1;
        if not line.initial[before_index].is_removed() {
            level_before = line.explicit[before_index];
            break;
        }
    }
    let mut level_after := line.paragraph;
    if not line.initial[last].is_isolate() {
        for index in last + 1 .. line.characters.count {
            if not line.initial[index].is_removed() {
                level_after = line.explicit[index];
                break;
            }
        }
    }
    let edge_start := direction_of(math.max(level_before, level));
    let edge_end := direction_of(math.max(level_after, level));

    let mut classes := meta.unwritten(Class[CHARACTERS_MAX]);
    for at in 0 .. count {
        classes[at] = line.classes[u64.(sequence[at])];
    }

    // W1: a nonspacing mark is what it sits on.
    for at in 0 .. count {
        if classes[at] == .nonspacing_mark {
            let before := if at == 0 { edge_start } else { classes[at - 1] };
            classes[at] = if before.is_isolate() or before == .pop_isolate { .other_neutral } else { before };
        }
    }
    // W2 and W3: a European number after Arabic letters is an Arabic one.
    let mut strong := edge_start;
    for at in 0 .. count {
        let class := classes[at];
        if class == .left or class == .right or class == .arabic_letter {
            strong = class;
        }
        if class == .european_number and strong == .arabic_letter {
            classes[at] = .arabic_number;
        }
    }
    for at in 0 .. count {
        if classes[at] == .arabic_letter {
            classes[at] = .right;
        }
    }
    // W4: one separator between two numbers of a kind joins them.
    if count > 2 {
        for at in 1 .. count - 1 {
            let before := classes[at - 1];
            let is_between := before == classes[at + 1];
            let joins := (classes[at] == .european_separator and before == .european_number)
                or (classes[at] == .common_separator and (before == .european_number or before == .arabic_number));
            if is_between and joins {
                classes[at] = before;
            }
        }
    }
    // W5: terminators that touch a European number are part of it.
    let mut at: u64 = 0;
    while at < count limit iterations CHARACTERS_MAX + 1 {
        if classes[at] != .european_terminator {
            at += 1;
            continue;
        }
        let mut end := at;
        while end < count and classes[end] == .european_terminator limit iterations CHARACTERS_MAX + 1 {
            end += 1;
        }
        let is_touching := (at > 0 and classes[at - 1] == .european_number)
            or (end < count and classes[end] == .european_number);
        if is_touching {
            for index in at .. end {
                classes[index] = .european_number;
            }
        }
        at = end;
    }
    // W6 and W7: what is left of them is neutral, and a European number after text to the right is such text.
    strong = edge_start;
    for index in 0 .. count {
        switch classes[index] {
            case .european_separator, .european_terminator, .common_separator: {
                classes[index] = .other_neutral;
            };
            case .left, .right: {
                strong = classes[index];
            };
            case .european_number if strong == .left: {
                classes[index] = .left;
            };
            case _: {};
        }
    }

    line.brackets_resolve(sequence, edge_start, classes[..count]);

    // N1 and N2: neutrals between two of one direction take it, and the embedding's otherwise.
    at = 0;
    while at < count limit iterations CHARACTERS_MAX + 1 {
        if not classes[at].is_neutral() {
            at += 1;
            continue;
        }
        let mut end := at;
        while end < count and classes[end].is_neutral() limit iterations CHARACTERS_MAX + 1 {
            end += 1;
        }
        let before := if at == 0 { edge_start } else { classes[at - 1].strong() };
        let after := if end == count { edge_end } else { classes[end].strong() };
        let direction := if before == after { before } else { direction_of(level) };
        for index in at .. end {
            classes[index] = direction;
        }
        at = end;
    }

    // I1 and I2.
    for index in 0 .. count {
        let class := classes[index];
        let is_number := class == .european_number or class == .arabic_number;
        let raise: u8 = if level % 2 == 0 {
            if class == .right { 1 } else if is_number { 2 } else { 0 }
        } else if class == .left or is_number {
            1
        } else {
            0
        };
        line.resolved[u64.(sequence[index])] = level + raise;
    }
};

const Opener := struct {
    /// The bracket that closes it.
    closer: u32;
    at: u16;
};

const Pair := struct {
    open: u16;
    close: u16;
};

/// Rule N0: a pair of brackets takes the direction of what it holds, or else of what is before it.
const Line.brackets_resolve := fn(line: *Line, sequence: Slice(*u16), edge: Class, classes: Slice(*mut Class)) {
    let mut open: list.Fixed(Opener, BRACKET_DEPTH_MAX) = .{};
    let mut pairs: list.Fixed(Pair, CHARACTERS_MAX / 2) = .{};
    for at in 0 .. sequence.count {
        if classes[at] != .other_neutral {
            continue;
        }
        let character := line.characters[u64.(sequence[at])];
        let .some(bracket) := bracket_of(character) else {
            continue;
        };
        if bracket.is_opening {
            if open.push(.{ closer = bracket_canonical(bracket.pair), at = convert.exact(u16, at) }) is .error {
                break;
            }
            continue;
        }
        let closer := bracket_canonical(character);
        let mut depth := open.count;
        while depth > 0 limit iterations CHARACTERS_MAX + 1 {
            depth -= 1;
            if open[depth].closer == closer {
                push(&mut pairs, .{ open = open[depth].at, close = convert.exact(u16, at) });
                open.truncate(depth);
                break;
            }
        }
    }

    // By their openers. A line holds a handful, so insertion does.
    for index in 1 .. math.max(pairs.count, 1) {
        let pair := pairs[index];
        let mut to := index;
        while to > 0 and pairs[to - 1].open > pair.open limit iterations CHARACTERS_MAX + 1 {
            pairs[to] = pairs[to - 1];
            to -= 1;
        }
        pairs[to] = pair;
    }

    let embedding := direction_of(line.explicit[u64.(sequence[0])]);
    for pair in pairs.view() {
        let mut has_embedding: b8 = false;
        let mut has_opposite: b8 = false;
        for at in u64.(pair.open) + 1 .. u64.(pair.close) {
            let strong := classes[at].strong();
            has_embedding = has_embedding or strong == embedding;
            has_opposite = has_opposite or (strong != .other_neutral and strong != embedding);
        }
        if not has_embedding and not has_opposite {
            continue;
        }
        let mut direction := embedding;
        if not has_embedding {
            direction = edge;
            let mut at := u64.(pair.open);
            while at > 0 limit iterations CHARACTERS_MAX + 1 {
                at -= 1;
                let strong := classes[at].strong();
                if strong != .other_neutral {
                    direction = strong;
                    break;
                }
            }
        }
        for bracket_at in &.{ u64.(pair.open), u64.(pair.close) } {
            classes[*bracket_at] = direction;
            // The marks on a bracket go with it.
            for at in *bracket_at + 1 .. sequence.count {
                if line.initial[u64.(sequence[at])] != .nonspacing_mark {
                    break;
                }
                classes[at] = direction;
            }
        }
    }
};

/// Rule L1.
const Line.white_space_reset := fn(line: *mut Line) {
    let mut is_trailing: b8 = true;
    let mut index := line.characters.count;
    while index > 0 limit iterations CHARACTERS_MAX + 1 {
        index -= 1;
        let class := line.initial[index];
        if class == .segment_separator or class == .paragraph_separator {
            is_trailing = true;
        } else if class != .white_space
            and class != .pop_isolate
            and not class.is_isolate()
            and not class.is_removed()
            {
                is_trailing = false;
            }
        if is_trailing {
            line.resolved[index] = line.paragraph;
        }
    }
};

/// Whether a line could need reordering at all, which for most is settled by their bytes alone.
pub const has_right_to_left := fn(value: String, direction: Direction = .automatic) -> b8 {
    if direction == .right_to_left {
        return true;
    }
    let bytes := value.bytes();
    let mut at: u64 = 0;
    while at < bytes.count limit iterations bytes.count {
        if bytes[at] < RIGHT_TO_LEFT_LEAD_MIN {
            at += 1;
            continue;
        }
        let .character(found) := text.decode(bytes[at..]) else {
            return false;
        };
        at += found.count;
        switch class_of(found.value.value()) {
            case .right, .arabic_letter, .arabic_number, .right_embedding: { return true; };
            case .right_override, .right_isolate, .first_strong_isolate: { return true; };
            case _: {};
        }
    }
    return false;
};

const Text := struct {
    /// Both arrays hold nothing from `count` on, which `characters_read` leaves so.
    characters: u32[CHARACTERS_MAX] = .{};
    /// Where each begins, and after them where the last one ends.
    offsets: u64[CHARACTERS_MAX + 1] = .{};
    count: u64 = 0;
};

/// The characters of `value` that fit a line, into the `read` that `Text` made: it is too big to be returned.
const characters_read := fn(value: String, read: *mut Text) {
    read.offsets[0] = 0;
    for character in value {
        if read.count == CHARACTERS_MAX {
            break;
        }
        read.characters[read.count] = character.value();
        read.offsets[read.count + 1] = read.offsets[read.count] + text.encode(character).count;
        read.count += 1;
    }
};

/// Whether a line reads from the right, which says at which end it goes on.
pub const is_paragraph_leftward := fn(value: String, direction: Direction = .automatic) -> b8 {
    if direction != .automatic or not has_right_to_left(value) {
        return direction == .right_to_left;
    }
    let mut read: Text = .{};
    characters_read(value, &mut read);
    return levels_of(read.characters[..read.count], direction).paragraph == 1;
};

/// The runs of one line from left to right, so laying them out is a walk that puts each after the one before.
pub const runs_of := fn(value: String, direction: Direction = .automatic) -> Runs {
    let mut read: Text = .{};
    characters_read(value, &mut read);
    let resolved := levels_of(read.characters[..read.count], direction);
    let mut runs: Runs = .{};
    let mut end: u64 = 0;
    for index in 0 .. read.count {
        let level := resolved.levels[index];
        let count := read.offsets[index + 1] - end;
        if runs.count > 0 and runs[runs.count - 1].level == level {
            runs[runs.count - 1].count += count;
        } else if runs.push(.{ offset = end, count, level }) is .error {
            break;
        }
        end += count;
    }
    if end < value.count and runs.push(
        .{ offset = end, count = value.count - end, level = resolved.paragraph },
    ) is .error {
        let last := &mut runs[runs.count - 1];
        last.count = value.count - last.offset;
        last.level = resolved.paragraph;
    }
    reorder(&mut runs);
    return runs;
};

/// Rule L2. A run has one level, so turning runs around turns their characters around.
const reorder := fn(runs: *mut Runs) {
    let mut highest: u8 = 0;
    for run in runs.view() {
        highest = math.max(highest, run.level);
    }
    let mut level := highest;
    while level > 0 limit iterations u64.(DEPTH_MAX) + 2 {
        let mut start: u64 = 0;
        while start < runs.count limit iterations RUNS_MAX {
            if runs[start].level < level {
                start += 1;
                continue;
            }
            let mut end := start;
            while end < runs.count and runs[end].level >= level limit iterations RUNS_MAX {
                end += 1;
            }
            for step in 0 .. (end - start) / 2 {
                let near := runs[start + step];
                runs[start + step] = runs[end - 1 - step];
                runs[end - 1 - step] = near;
            }
            start = end;
        }
        level -= 1;
    }
};

const Edge := struct {
    candidates: list.Fixed(Caret, 2) = .{};
    chosen: Choice = .open;
};

const Choice := union {
    open;
    /// Every candidate already stands elsewhere.
    empty;
    candidate: u64;
};

const Edge.caret := fn(edge: *Edge) -> ?Caret {
    return if let .candidate(index) := edge.chosen { .some(edge.candidates[index]) } else { .none };
};

/// The places a caret can stand at in a line of these runs, from left to right. Where two runs meet, one place is the
/// end of one offset's run and the start of another's. It takes the offset that has no other place, so a caret stepping
/// along meets each once and moves by one character at a time.
pub const carets_of := fn(value: String, runs: *Runs) -> Carets {
    let mut edges: Edge[RUNS_MAX + 1] = .{};
    for (index, run) in runs.view() |> iter.enumerate() {
        let left := if run.is_leftward() { run.end() } else { run.offset };
        let right := if run.is_leftward() { run.offset } else { run.end() };
        let before := &mut edges[index].candidates;
        // Two runs that meet at one offset share it.
        if before.count == 0 or before[0].offset != left {
            push(before, .{ offset = left, run = index });
        }
        push(&mut edges[index + 1].candidates, .{ offset = right, run = index });
    }

    // An edge with one free candidate takes it, which may fill the next. Where only edges with two are left, the run
    // nearer the paragraph's level wins one and the rest follows from that. The line's two ends have one from the start.
    let count := if runs.count > 0 { runs.count + 1 } else { 0 };
    let mut is_settled: b8 = false;
    while not is_settled limit iterations RUNS_MAX + 2 {
        let mut has_moved: b8 = false;
        let mut open: ?u64 = .none;
        for index in 0 .. count {
            if not (edges[index].chosen is .open) {
                continue;
            }
            let mut free: list.Fixed(u64, 2) = .{};
            for candidate in 0 .. edges[index].candidates.count {
                if not is_taken(edges[..count], edges[index].candidates[candidate].offset) {
                    push(&mut free, candidate);
                }
            }
            if free.count == 2 {
                open = .some(open.or(index));
                continue;
            }
            edges[index].chosen = if free.count == 0 { .empty } else { .{ candidate = free[0] } };
            has_moved = true;
        }
        if has_moved {
            continue;
        }
        if let .some(index) := open {
            let candidates := &edges[index].candidates;
            let is_first := runs[candidates[0].run].level <= runs[candidates[1].run].level;
            edges[index].chosen = .{ candidate = if is_first { 0 } else { 1 } };
        } else {
            is_settled = true;
        }
    }

    let mut carets := Carets.{ value, runs = *runs };
    for index in 0 .. count {
        carets.edges[index] = edges[index].caret();
    }
    return carets;
};

const is_taken := fn(edges: Slice(*Edge), offset: u64) -> b8 {
    for edge in edges {
        if let .some(caret) := edge.caret() and caret.offset == offset {
            return true;
        }
    }
    return false;
};

pub const Carets.walk := fn(carets: Carets) -> Carets {
    return carets;
};

pub const Carets.next := fn(carets: *mut Carets) -> ?Caret {
    // At each run its edge, which may be empty, and then what lies within.
    while carets.run < carets.runs.count limit iterations RUNS_MAX * 2 + 1 {
        let index := carets.run;
        let run := &carets.runs[index];
        let .some(offset) := carets.offset else {
            carets.offset = .some(if run.is_leftward() { run.end() } else { run.offset });
            if let .some(caret) := carets.edges[index] {
                return .some(caret);
            }
            continue;
        };
        let beside := if run.is_leftward() {
            boundary_before(carets.value, offset)
        } else {
            boundary_after(carets.value, offset)
        };
        if beside > run.offset and beside < run.end() {
            carets.offset = .some(beside);
            return .some(.{ offset = beside, run = index });
        }
        carets.run += 1;
        carets.offset = .none;
    }
    if carets.run > carets.runs.count {
        return .none;
    }
    carets.run += 1;
    return carets.edges[carets.runs.count];
};

const boundary_before := fn(value: String, offset: u64) -> u64 {
    let mut at := math.subtract_saturate(offset, 1);
    while not value.is_boundary(at) limit iterations text.CHARACTER_BYTES_MAX {
        at -= 1;
    }
    return at;
};

const boundary_after := fn(value: String, offset: u64) -> u64 {
    let mut at := math.min(offset + 1, value.count);
    while not value.is_boundary(at) limit iterations text.CHARACTER_BYTES_MAX {
        at += 1;
    }
    return at;
};

pub const Step := enum u8 {
    left;
    right;
};

/// The offset one place beside `caret` as the line is drawn, so an arrow walks text the way it looks.
pub const caret_step := fn(value: String, caret: u64, step: Step, direction: Direction = .automatic) -> u64 {
    let runs := runs_of(value, direction);
    let mut before: ?u64 = .none;
    let mut is_past: b8 = false;
    for place in carets_of(value, &runs) {
        if is_past {
            return place.offset;
        }
        if place.offset != caret {
            before = .some(place.offset);
        } else if step == .left {
            return before.or(caret);
        } else {
            is_past = true;
        }
    }
    return caret;
};
