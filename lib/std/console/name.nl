//! The names commands and variables go by, what a line may be completed to, and what a type is to a console.
scope name;

const calls := scope "std/console/call";
const iter := scope "std/iter";
const list := scope "std/list";
const meta := scope "std/meta";
const shell := scope "std/console/shell";
const text := scope "std/text";

/// So that an agent's tool, whose name has at most 64 bytes, can be called as the command is.
pub const NAME_BYTES_MAX: u64 = 64;

pub const CANDIDATES_MAX: u64 = 32;

pub const Candidate := struct {
    /// What stands on the line for it.
    word: String;
    /// What it is, for the person who chooses.
    documentation: String = "";
};

/// What a word may become. A type that a command takes and whose values only the running program knows attaches
/// `candidates: fn(found: *mut Candidates)`, which offers them.
pub const Candidates := struct {
    /// What is typed of the word.
    prefix: String;
    /// Whom the words are for. A type that offers what not everybody may see asks `console.allows(caller, ...)`.
    console: shell.Console;
    caller: *calls.Caller;
    items: list.Fixed(Candidate, CANDIDATES_MAX) = .{};
    /// Fitting ones past the room there is.
    left_out: u64 = 0;
};

pub const Offer: type = fn(found: *mut Candidates);

/// Keeps `word` where it begins with what is typed, once. It must live as long as the hint: a constant, or what stands in
/// `context.temporary`.
pub const Candidates.offer := fn(found: *mut Candidates, word: String, documentation: String = "") {
    if text.strip_prefix_with(word, found.prefix, .{ ignore_ascii_case = true }) is .none {
        return;
    }
    if found.items.view() |> iter.any(fn[word](held) held.word == word) {
        return;
    }
    if found.items.push(.{ word, documentation }) is .error(_) {
        found.left_out += 1;
    }
};

/// The longest text every candidate begins with, to which one key press completes a word.
pub const Candidates.common := fn(found: *Candidates) -> String {
    let items := found.items.view();
    if items.count == 0 {
        return "";
    }
    let mut shared := items[0].word;
    for candidate in items[1..] {
        let mut count: u64 = 0;
        for (left, right) in shared.bytes() |> iter.zip(candidate.word.bytes()) {
            if *left != *right {
                break;
            }
            count += 1;
        }
        shared = text.truncate(shared, count);
    }
    return shared;
};

/// What a name may hold, as a word of a line and as an agent's tool: letters, digits, `_` and `-`.
pub const check := fn(name: String, span: meta.Span, found: *mut meta.Diagnostic[]) {
    let is_plain := name.bytes() |> iter.all(fn(byte) text.is_letter_or_digit(*byte) or *byte == '_' or *byte == '-');
    if name.count == 0 or name.count > NAME_BYTES_MAX or not is_plain or not text.is_letter(name.bytes()[0]) {
        let message := f"`{name}` is no name for a console: a letter, then letters, digits, `_` and `-`";
        push(found, meta.Diagnostic.error(span, message));
    }
};

pub const take := fn(name: String, span: meta.Span, taken: *mut String[], found: *mut meta.Diagnostic[]) {
    if taken.items |> iter.any(fn[name](held) *held == name) {
        push(found, meta.Diagnostic.error(span, f"`{name}` is already a name on this console"));
    }
    push(taken, name);
};

/// Whether `T` is a struct that stands for its fields, and no value one word gives, as a duration is.
pub const is_record := fn(T: type) -> b8 {
    if T == String or meta.is_attached(T, "parse") or meta.is_attached(T, "format") {
        return false;
    }
    return meta.kind(T) is .struct and meta.generic(T) == void;
};

/// Compile time code alone calls it, whose arena is the compiler's memory.
pub const push := fn(items: *mut $T[], item: T) {
    if items.push(item) is .error(_) {
        meta.trap(.out_of_memory, "no memory to describe a console");
    }
};
