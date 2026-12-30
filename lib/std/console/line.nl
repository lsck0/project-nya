//! A line of a console into its words, and a script into its lines. Both take whatever somebody typed or sent.
//!
//! Words stand between spaces. Between two `"` a word holds spaces too, `\"` is a quote there and `\\` a backslash. In a
//! script a line ends at its end or at `;`, and `#` begins a comment, neither of them within quotes.
scope line;

const arena := scope "std/arena";
const error := scope "std/error";
const io := scope "std/io";
const iter := scope "std/iter";
const text := scope "std/text";

pub const LINE_BYTES_MAX: u64 = 4096;
pub const WORDS_MAX: u64 = 256;

pub const LineError := union {
    /// How many bytes it has.
    too_long: u64;
    too_many_words;
    /// The byte of the quote nothing closes.
    open_quote: u64;
    /// The byte of a control character, which could forge a line of a log.
    control_character: u64;
    out_of_memory;
};

pub const LineError.format := fn(
    failure: *LineError,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(
        switch *failure {
            case .too_long(count): { f"the line has {count} bytes, and {LINE_BYTES_MAX} are the most" };
            case .too_many_words: { f"the line has more than {WORDS_MAX} words" };
            case .open_quote(at): { f"the quote at byte {at} is never closed" };
            case .control_character(at): { f"byte {at} is a control character" };
            case .out_of_memory: { "no memory is left to read the line" };
        },
    )!;
};

pub const Words := struct {
    items: Slice(*String);
    /// The byte each begins at.
    starts: Slice(*u64);
    /// Whether the line ends within the last word, which a completion then goes on with.
    is_open: b8;
    /// Whether that word began with a quote nothing closed.
    is_quoted: b8;
};

/// `takes_open` takes a quote nothing closes, for a line that is still being typed.
pub const split := fn(line: String, memory: *mut arena.Arena, takes_open: b8 = false) -> Result(Words, LineError) {
    if line.count > LINE_BYTES_MAX {
        return .error(.too_long(line.count));
    }
    let mut items: String[] = .create(memory);
    let mut starts: u64[] = .create(memory);
    let mut word := text.Buffer.create(memory);
    let mut is_word := false;
    let mut is_escaped := false;
    let mut opening: ?u64 = .none;
    let mut at: u64 = 0;
    for character in line {
        let here := at;
        at += text.encode(character).count;
        if text.is_control(character.value()) and character != '\t' {
            return .error(.control_character(here));
        }
        if is_escaped {
            if character != '"' and character != '\\' {
                word.write('\\')!;
            }
            word.write(character)!;
            is_escaped = false;
            continue;
        }
        if opening is .some(_) {
            if character == '"' {
                opening = .none;
            } else if character == '\\' {
                is_escaped = true;
            } else {
                word.write(character)!;
            }
            continue;
        }
        if text.is_space(character.value()) {
            if is_word {
                items.push(word.view())!;
                word = text.Buffer.create(memory);
                is_word = false;
            }
            continue;
        }
        if not is_word {
            if items.items.count == WORDS_MAX {
                return .error(.too_many_words);
            }
            is_word = true;
            starts.push(here)!;
        }
        if character == '"' {
            opening = .some(here);
        } else {
            word.write(character)!;
        }
    }
    if let .some(opened) := opening and not takes_open {
        return .error(.open_quote(opened));
    }
    if is_word {
        items.push(word.view())!;
    }
    return .value(.{ items = items.items, starts = starts.items, is_open = is_word, is_quoted = opening is .some(_) });
};

/// A word as `split` reads it back.
pub const quoted := fn(word: String, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let is_plain := word.count > 0
        and word.bytes()
        |> iter.all(
            fn(byte) not text.is_space(*byte) and *byte != '"' and *byte != ';' and *byte != '#' and *byte != '\\',
        );
    if is_plain {
        return .value(word);
    }
    let mut out := text.Buffer.create(memory);
    out.write('"')!;
    for character in word {
        if character == '"' or character == '\\' {
            out.write('\\')!;
        }
        out.write(character)!;
    }
    out.write('"')!;
    return .value(out.view());
};

/// The words of `Slice(*String)` arguments as the one text they were.
pub const joined := fn(words: Slice(*String), memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let mut out := text.Buffer.create(memory);
    for (index, word) in words |> iter.enumerate() {
        out.write(if index == 0 { "" } else { " " })!;
        out.write(*word)!;
    }
    return .value(out.view());
};

/// The line that words after a key or a name stand for. One word is a whole line, which quotes held together and which may
/// hold several commands. Of more, each stays the word it was.
pub const of_words := fn(words: Slice(*String), memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    if words.count == 1 {
        return .value(words[0]);
    }
    let mut parts: String[] = .create(memory);
    for word in words {
        parts.push(quoted(*word, memory)!)!;
    }
    return joined(parts.items, memory);
};

/// One command of a script, with the line of the file it stands on.
pub const Statement := struct {
    line: String;
    number: u64;
};

/// Walks the commands of a script, comments and empty lines left out: `for statement in line.statements(source) { ... }`.
pub const statements := fn(source: String) -> Statements {
    return .{ source };
};

pub const Statements := struct {
    source: String;
    at: u64 = 0;
    number: u64 = 1;
};

pub const Statements.Item := Statement;

pub const Statements.walk := fn(walk: Statements) -> Statements {
    return walk;
};

pub const Statements.next := fn(walk: *mut Statements) -> ?Statement {
    let bytes := walk.source.bytes();
    while walk.at < bytes.count limit none {
        let start := walk.at;
        let number := walk.number;
        let mut end := start;
        let mut comment: ?u64 = .none;
        let mut is_quoted := false;
        // A quote ends with its line at the latest, or one forgotten would swallow the rest of the script.
        while end < bytes.count and bytes[end] != '\n' limit none {
            let byte := bytes[end];
            if comment is .none {
                if is_quoted and byte == '\\' and end + 1 < bytes.count and bytes[end + 1] != '\n' {
                    end += 1;
                } else if byte == '"' {
                    is_quoted = not is_quoted;
                } else if byte == '#' and not is_quoted {
                    comment = .some(end);
                } else if byte == ';' and not is_quoted {
                    break;
                }
            }
            end += 1;
        }
        walk.at = end + 1;
        if end < bytes.count and bytes[end] == '\n' {
            walk.number += 1;
        }
        // Every end found is an ASCII byte, so it cuts no character.
        let line := text.trim(text.get(walk.source, start .. comment.or(end)).or(""));
        if line.count > 0 {
            return .some(.{ line, number });
        }
    }
    return .none;
};
