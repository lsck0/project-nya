//! The variables of a console: values of the program that are read, set and followed by name. A function tagged
//! `#console.Variable` says where one is, since no value of a program stands outside a function, and every field of a
//! struct it gives is a variable of its own, `graphics.shadows.distance`.
//!
//! A variable belongs to the thread that ticks the console. A text that was set stands in the heap the program names in
//! `Options.texts` and outlives the console. The next `set` gives back the one it replaces, or while a recording stands
//! the end of that recording does: whoever keeps a text of a variable for longer copies it.
scope variable;

const arena := scope "std/arena";
const calls := scope "std/console/call";
const cli := scope "std/cli";
const commands := scope "std/console/command";
const convert := scope "std/convert";
const error := scope "std/error";
const heap := scope "std/heap";
const io := scope "std/io";
const iter := scope "std/iter";
const list := scope "std/list";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
const names := scope "std/console/name";
const shell := scope "std/console/shell";
const text := scope "std/text";
const .{ secret } := scope "std/text";

/// How deep the structs of a variable are walked.
const DEPTH_MAX: u64 = 8;

/// Tags the function that gives a value's place, `fn() -> *mut T`, or the value alone where nobody sets it,
/// `fn() -> T`. What its type and the fields' tags say is what a console allows: a number of a type with a predicate
/// stays within it, and a `#secret` field is neither shown nor set.
///
/// ```nya
/// /// How the picture is drawn.
/// #console.Variable
/// const graphics := fn() -> *mut Graphics { return &mut context.state.graphics; };
/// ```
pub const Variable := struct {
    /// The function's own name where it is empty.
    #tag.Key
    name: String = "";
    /// Who may set it, and who may read it.
    role: commands.Role = .owner;
    /// Read alone, though it has a place.
    is_fixed: b8 = false;
};

pub const Variable.check := fn(variable: *Variable, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let mut found := list.DynamicArray(meta.Diagnostic).create(meta.arena());
    let name := if variable.name.count > 0 { variable.name } else { target.name };
    names.check(name, meta.tag_span(target, Variable).or(target.span), &mut found);
    if meta.parameters(target).count > 0 or meta.result(target) == void or meta.result(target) == noreturn {
        names.push(
            &mut found,
            meta.Diagnostic.error(
                target.span,
                "a console's variable is a function without parameters that gives a place",
            ),
        );
    }
    return found.items;
};

@check
const variables_check := fn(_: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut found := list.DynamicArray(meta.Diagnostic).create(meta.arena());
    let mut taken := list.DynamicArray(String).create(meta.arena());
    for entry in VARIABLES {
        names.take(name_of(entry), entry.target.span, &mut taken, &mut found);
    }
    return found.items;
};

const VARIABLES := meta.tagged(Variable);

const name_of := fn(entry: *meta.Tagged(Variable)) -> String {
    return if entry.tag.name.count > 0 { entry.tag.name } else { entry.target.name };
};

/// One value, a constant.
pub const Information := struct {
    /// `graphics.shadows.distance`.
    name: String;
    documentation: String;
    type_name: String;
    /// What may be written, as help shows it: `<u32>`, or the names of an enum.
    expected: String;
    choices: Slice(*cli.Choice);
    role: commands.Role;
    is_fixed: b8;
    is_secret: b8;
    site: meta.Location;
    /// Its variable's place among the tagged functions: the values of one variable stand side by side in `INFORMATION`.
    root: u64 = 0;
};

/// Every value of every variable, a struct's fields in its place.
pub const INFORMATION: Slice(*Information) = informations();

/// Where the values of each variable stand in `INFORMATION`.
const Leaves := struct {
    /// The variable's own name.
    name: String;
    first: u64;
    count: u64;
};

const ROOTS: Slice(*Leaves) = roots_leaves();

/// The names of the values that only the owner sees.
const PRIVATE_NAMES: Slice(*String) = names_private_listed();

pub const find := fn(name: String) -> ?*Information {
    return INFORMATION |> iter.find(fn[name](information) information.name == name);
};

const roots_leaves := fn() -> Slice(*Leaves) {
    let mut found := list.DynamicArray(Leaves).create(meta.arena());
    unroll for entry in VARIABLES {
        names.push(&mut found, .{ name = name_of(entry), first = 0, count = 0 });
    }
    for index in 0 .. INFORMATION.count {
        let leaves := &mut found.items[INFORMATION[index].root];
        if leaves.count == 0 {
            leaves.first = index;
        }
        leaves.count += 1;
    }
    return found.items;
};

const names_private_listed := fn() -> Slice(*String) {
    let mut found := list.DynamicArray(String).create(meta.arena());
    for information in INFORMATION {
        if not commands.Role.operator.covers(information.role) {
            names.push(&mut found, information.name);
        }
    }
    return found.items;
};

const informations := fn() -> Slice(*Information) {
    let mut found := list.DynamicArray(Information).create(meta.arena());
    let mut roots: u64 = 0;
    unroll for entry in VARIABLES {
        let root: Information = .{
            name = name_of(entry),
            documentation = meta.documentation(entry.target),
            type_name = "",
            expected = "",
            choices = .{},
            role = entry.tag.role,
            is_fixed = entry.tag.is_fixed or not (meta.kind(meta.result(entry.target)) is .pointer),
            is_secret = false,
            site = entry.target.location,
            root = roots,
        };
        describe(HeldBy(entry.target), root, 0, &mut found);
        roots += 1;
    }
    return found.items;
};

/// What the place holds.
const HeldBy := fn(target: meta.Declaration) -> type {
    let given := meta.result(target);
    return if meta.kind(given) is .pointer { meta.part_types(given)[0] } else { given };
};

const describe := fn(T: type, held: Information, depth: u64, found: *mut Information[]) {
    if names.is_record(T) and depth < DEPTH_MAX and not held.is_secret {
        unroll for field in meta.fields(T) {
            let mut part := held;
            part.name = f"{held.name}.{field.name}";
            part.documentation = field.documentation;
            part.is_secret = meta.tag_find(field, secret) is .some(_) or meta.tag_find(field.type, secret) is .some(_);
            describe(field.type, part, depth + 1, found);
        }
        return;
    }
    let mut whole := held;
    whole.is_secret = whole.is_secret or meta.holds_secret(T);
    whole.type_name = meta.type_info(T).name;
    if whole.is_secret {
        whole.is_fixed = true;
    } else if is_settable(T) {
        const FORM := cli.form(Written(T), "set", "");
        whole.expected = FORM.parameters[0].expected;
        whole.choices = FORM.parameters[0].choices;
    } else {
        whole.is_fixed = true;
    }
    names.push(found, whole);
};

/// Whether one word gives a whole `T` that owns nothing but a text, which the console can keep.
const is_settable := fn(T: type) -> b8 {
    let Inner := if meta.generic(T) == Option { meta.argument_types(T)[0] } else { T };
    if Inner == String {
        return true;
    }
    return switch meta.kind(Inner) {
        case .integer, .float, .boolean, .enum: { true };
        case .distinct: { is_settable(meta.part_types(Inner)[0]) };
        case _: { meta.is_attached(Inner, "parse") and not holds_pointer(Inner) };
    };
};

const holds_pointer := fn(T: type) -> b8 {
    return switch meta.kind(T) {
        case .integer, .float, .boolean, .enum: { false };
        case .distinct: { holds_pointer(meta.part_types(T)[0]) };
        case .struct: { meta.fields(T) |> iter.any(fn(field) holds_pointer(field.type)) };
        case _: { true };
    };
};

/// The value as the argument of a command, so that `std/cli` reads it as it reads any other.
const Written := fn(T: type) -> type {
    return struct {
        #cli.Positional
        value: T;
    };
};

/// Whether a value set for `name` has to stay secret: that of a `#secret` field, and of a name nobody knows, which may be
/// one misspelt.
pub const is_secret_name := fn(name: String) -> b8 {
    let .some(information) := find(name) else {
        return true;
    };
    return information.is_secret;
};

/// Whether the arguments name a variable that only the owner sees. An operator reads the log, so they do not stand there.
pub const names_private := fn(given: *commands.Given) -> b8 {
    for private in PRIVATE_NAMES {
        let is_named := switch *given {
            case .words(words): {
                words |> iter.any(fn[private](word) text.contains(*word, *private))
            };
            case .json(written): { text.contains(written, *private) };
        };
        if is_named {
            return true;
        }
    }
    return false;
};

pub const SetError := union {
    /// There is none, or it is not this caller's.
    unknown;
    /// The program alone sets it.
    fixed;
    /// The words do not read as a value of its type.
    usage: String;
    /// The struct it stands in takes no such value.
    broken: String;
    /// The program named no memory for texts, `Options.texts`.
    no_memory_for_texts;
    out_of_memory;
};

pub const SetError.format := fn(failure: *SetError, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(
        switch *failure {
            case .unknown: { "there is no such variable for you" };
            case .fixed: { "the program alone sets this variable" };
            case .usage(usage): { usage };
            case .broken(clause): { f"the value would break {clause}" };
            case .no_memory_for_texts: { "this program keeps no texts that a console sets" };
            case .out_of_memory: { "no memory is left to keep the value" };
        },
    )!;
};

/// Whether `caller` may see every value under `name`, a whole struct's too. False for a name nobody has, so nothing
/// tells the two apart.
pub const is_readable := fn(console: shell.Console, caller: *calls.Caller, name: String) -> b8 {
    let mut found := false;
    for root in ROOTS {
        // A value under `name` stands in a variable that `name` stands in, or that stands in `name`, and in no other.
        if path_in(name, root.name) is .none and path_in(root.name, name) is .none {
            continue;
        }
        for index in root.first .. root.first + root.count {
            let information := &INFORMATION[index];
            if path_in(information.name, name) is .some(_) {
                if not console.allows(caller, .variable(information)) {
                    return false;
                }
                found = true;
            }
        }
    }
    return found;
};

/// Writes the value of `name`, or of every field where it is a struct, and says whether there is one for `caller`. A
/// secret is `<redacted>`.
pub const read := fn(
    console: shell.Console,
    caller: *calls.Caller,
    name: String,
    out: *mut io.Writer,
) -> Result(b8, error.Error) {
    if not is_readable(console, caller, name) {
        return .value(false);
    }
    unroll for entry in VARIABLES {
        if let .some(path) := path_in(name, name_of(entry)) {
            return shown(entry.target, path, out);
        }
    }
    return .value(false);
};

/// `` for `graphics` itself and `shadows.distance` for `graphics.shadows.distance`. `graphics.` is no name.
const path_in := fn(name: String, root: String) -> ?String {
    let rest := text.strip_prefix(name, root)?;
    if rest.count == 0 {
        return .some("");
    }
    let path := text.strip_prefix(rest, ".")?;
    return if path.count == 0 { .none } else { .some(path) };
};

const shown := fn($target: meta.Declaration, path: String, out: *mut io.Writer) -> Result(b8, error.Error)
requires meta.kind(meta.result(target)) is .pointer
{
    return part_write(target(), path, out);
};

const shown := fn($target: meta.Declaration, path: String, out: *mut io.Writer) -> Result(b8, error.Error)
requires not (meta.kind(meta.result(target)) is .pointer)
{
    let value := target();
    return part_write(&value, path, out);
};

const part_write := fn(value: *$T, path: String, out: *mut io.Writer) -> Result(b8, error.Error) {
    if path.count == 0 {
        if meta.tag_find(T, secret) is .some(_) {
            out.write("<redacted>")!;
        } else {
            // The debug form shows a `#secret` field as `<redacted>`.
            out.write(f"{*value:?}")!;
        }
        return .value(true);
    }
    if names.is_record(T) {
        let (first, rest) := text.cut(path, '.').or((path, ""));
        unroll for field in meta.fields(T) {
            if field.name == first {
                if meta.tag_find(field, secret) is .some(_) {
                    out.write("<redacted>")!;
                    return .value(true);
                }
                let held := meta.field_get(*value, field);
                return part_write(&held, rest, out);
            }
        }
    }
    return .value(false);
};

/// The texts a console has set, one place for each of `INFORMATION`.
pub const Texts := struct {
    /// The program's. It outlives every reader of its variables, the console among them.
    memory: ?*mut heap.Heap = .none;
    held: Slice(*mut Slice(*mut u8)) = .{};
    /// While a recording stands, since the program may put a state back that has a text replaced since.
    is_keeping: b8 = false;
    /// The texts kept so, `replaced_count` of them. The list stands in `memory` beside them, so that a recording which is full
    /// refuses no `set`.
    replaced: Slice(*mut Slice(*mut u8)) = .{};
    replaced_count: u64 = 0;
};

/// Room for one more text kept, asked for before anything is changed.
const Texts.keep_reserve := fn(texts: *mut Texts, memory: *mut heap.Heap) -> Result(void, arena.OutOfMemory) {
    if texts.replaced_count < texts.replaced.count {
        return;
    }
    let grown := memory.allocate(Slice(*mut u8), math.max(texts.replaced.count * 2, 16))!;
    for index in 0 .. texts.replaced_count {
        grown[index] = texts.replaced[index];
    }
    memory.free(texts.replaced);
    texts.replaced = grown;
};

/// Gives back every text kept for a recording but those a variable has now, after the program put a state back.
pub const Texts.sweep := fn(texts: *mut Texts) {
    let .some(memory) := texts.memory else {
        return;
    };
    let mut count: u64 = 0;
    for index in 0 .. texts.replaced_count {
        let held := texts.replaced[index];
        if is_in_use(held.start) {
            texts.replaced[count] = held;
            count += 1;
        } else {
            memory.free(held);
        }
    }
    texts.replaced_count = count;
    if count == 0 {
        memory.free(texts.replaced);
        texts.replaced = .{};
    }
};

/// The texts the variables have stay, and nobody keeps a list of them any more.
pub const Texts.close := fn(texts: *mut Texts) {
    texts.sweep();
    if let .some(memory) := texts.memory {
        memory.free(texts.replaced);
    }
    texts.replaced = .{};
    texts.replaced_count = 0;
};

const is_in_use := fn(start: *u8) -> b8 {
    unroll for entry in VARIABLES {
        if stands_in(entry.target, start) {
            return true;
        }
    }
    return false;
};

const stands_in := fn($target: meta.Declaration, start: *u8) -> b8
requires meta.kind(meta.result(target)) is .pointer
{
    return has_text(target(), start);
};

/// What no console sets has none of its texts.
const stands_in := fn($target: meta.Declaration, _: *u8) -> b8
requires not (meta.kind(meta.result(target)) is .pointer)
{
    return false;
};

/// Read through pointers, so that no part is copied on the way.
const has_text := fn(value: *mut $T, start: *u8) -> b8 {
    if T == String {
        if value.count == 0 {
            return false;
        }
        return meta.address(value.start) == meta.address(start);
    } else if meta.generic(T) == Option {
        return if let .some(held) := value { has_text(held, start) } else { false };
    } else if meta.kind(T) is .distinct {
        let mut base := meta.part_types(T)[0].(*value);
        return has_text(&mut base, start);
    } else if names.is_record(T) {
        unroll for field in meta.fields(T) {
            if has_text(meta.field_pointer(value, field), start) {
                return true;
            }
        }
    }
    return false;
};

/// Sets `name` to what `words` say. A value that does not fit changes nothing, and one that does changes its own field and
/// nothing beside it.
pub const write := fn(
    console: shell.Console,
    caller: *calls.Caller,
    name: String,
    words: Slice(*String),
    texts: *mut Texts,
) -> Result(void, SetError) {
    let found := INFORMATION |> iter.position(fn[name](information) information.name == name);
    let position := found.or_error(.unknown)!;
    let information := &INFORMATION[position];
    if not console.allows(caller, .variable(information)) {
        return .error(.unknown);
    }
    if information.is_fixed or information.is_secret {
        return .error(.fixed);
    }
    unroll for entry in VARIABLES {
        if let .some(path) := path_in(name, name_of(entry)) {
            return placed(entry.target, path, words, texts, position);
        }
    }
    return .error(.unknown);
};

const placed := fn(
    $target: meta.Declaration,
    path: String,
    words: Slice(*String),
    texts: *mut Texts,
    position: u64,
) -> Result(void, SetError)
requires meta.kind(meta.result(target)) is .pointer
{
    let place := target();
    let wanted := proposed(*place, path, words)!;
    return leaf_write(place, path, &wanted, texts, position);
};

const placed := fn(
    $target: meta.Declaration,
    _: String,
    _: Slice(*String),
    _: *mut Texts,
    _: u64,
) -> Result(void, SetError)
requires not (meta.kind(meta.result(target)) is .pointer)
{
    return .error(.fixed);
};

/// The value with the one part changed. Each struct on the way is made of its parts by `convert.checked`, which asks its
/// clause and gives none where it would not hold, so no `T` that breaks it ever stands anywhere.
const proposed := fn(value: $T, path: String, words: Slice(*String)) -> Result(T, SetError) {
    if path.count == 0 {
        return value_read(T, words);
    }
    if names.is_record(T) {
        let (first, rest) := text.cut(path, '.').or((path, ""));
        unroll for (index, field) in meta.fields(T) |> iter.enumerate() {
            if field.name == first {
                let part := proposed(meta.field_get(value, field), rest, words)!;
                return with_part(value, index, part);
            }
        }
    }
    return .error(.unknown);
};

const with_part := fn(value: $T, $index: u64, part: $P) -> Result(T, SetError) {
    const Parts := convert.Parts(T);
    let mut parts := *meta.cast(*Parts, &value);
    meta.field_set(&mut parts, meta.fields(Parts)[index], part);
    let .some(whole) := convert.checked(T, parts) else {
        let clause := meta.value_broken(T, meta.cast(*T, &parts));
        let words := if let .some(broken) := clause { f"`{broken}`" } else { meta.type_info(T).name };
        return .error(.broken(words));
    };
    return .value(whole);
};

/// Writes the one leaf out of `wanted`, which every struct around it has taken already.
const leaf_write := fn(
    place: *mut $T,
    path: String,
    wanted: *T,
    texts: *mut Texts,
    position: u64,
) -> Result(void, SetError) {
    if path.count == 0 {
        let mut owned: Slice(*mut u8) = .{};
        let value := text_owned(*wanted, texts, &mut owned)!;
        let replaced := texts.held[position];
        if replaced.count > 0 and let .some(memory) := texts.memory {
            if texts.is_keeping {
                if texts.keep_reserve(memory) is .error(_) {
                    memory.free(owned);
                    return .error(.out_of_memory);
                }
                texts.replaced[texts.replaced_count] = replaced;
                texts.replaced_count += 1;
            }
        }
        *place = value;
        texts.held[position] = owned;
        if not texts.is_keeping and replaced.count > 0 and let .some(memory) := texts.memory {
            memory.free(replaced);
        }
        return;
    }
    if names.is_record(T) {
        let (first, rest) := text.cut(path, '.').or((path, ""));
        unroll for field in meta.fields(T) {
            if field.name == first {
                let held := meta.field_get(*wanted, field);
                return leaf_write(meta.field_pointer(place, field), rest, &held, texts, position);
            }
        }
    }
    return .error(.unknown);
};

const value_read := fn(T: type, words: Slice(*String)) -> Result(T, SetError)
requires is_settable(T)
{
    const FORM := cli.form(Written(T), "set", "");
    let given := FORM.read(Written(T), words).map_error(fn(failure) SetError.usage(failure.usage.message))!;
    return .value(given.value);
};

const value_read := fn(T: type, _: Slice(*String)) -> Result(T, SetError)
requires not is_settable(T)
{
    return .error(.fixed);
};

/// The value with its text, a view of the caller's line until here, in the program's heap. `owned` is what `free` takes
/// back later.
const text_owned := fn(value: String, texts: *mut Texts, owned: *mut Slice(*mut u8)) -> Result(String, SetError) {
    let memory := texts.memory.or_error(.no_memory_for_texts)!;
    if value.count == 0 {
        return .value("");
    }
    let bytes := memory.allocate(u8, value.count)!;
    storage.copy(bytes, value.bytes());
    *owned = bytes;
    return .value(.{ start = bytes.start, count = bytes.count });
};

const text_owned := fn(value: ?$T, texts: *mut Texts, owned: *mut Slice(*mut u8)) -> Result(?T, SetError) {
    let .some(held) := value else {
        return .value(.none);
    };
    return .value(.some(text_owned(held, texts, owned)!));
};

/// A distinct type is made again over the copy, which has the same characters, so that its clause takes it as well.
const text_owned := fn(value: $T, texts: *mut Texts, owned: *mut Slice(*mut u8)) -> Result(T, SetError)
requires T != String and meta.kind(T) is .distinct
{
    let base := text_owned(meta.part_types(T)[0].(value), texts, owned)!;
    let .some(made) := convert.checked(T, base) else {
        if owned.count > 0 and let .some(memory) := texts.memory {
            memory.free(*owned);
        }
        *owned = .{};
        return .error(.broken(meta.type_info(T).name));
    };
    return .value(made);
};

const text_owned := fn(value: $T, _: *mut Texts, _: *mut Slice(*mut u8)) -> Result(T, SetError)
requires T != String and meta.generic(T) != Option and not (meta.kind(T) is .distinct)
{
    return .value(value);
};
