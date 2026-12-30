//! The checks every build runs over the typed program, R-138, R-246. `language/core` imports this scope, so they run
//! whether or not a program names it. A finding is a warning, but for a rule that a requirement makes an error. What a
//! template made is never reported, only what somebody wrote.
//!
//! A finding stands where its file is one of the project's: nobody can mend a library they only use. One the project
//! means to keep is listed, R-138:
//!
//! ```nya
//! #check.Allowlist.{ entries = .{ .{ rule = "function_length", place = "src/parser", name = "expression_read" } } }
//! ```
//!
//! What a tag may stand on is checked by the tag itself, `testing.Test.check` among them, R-175.
scope check;

const build := scope "std/build";
const convert := scope "std/convert";
const flags := scope "std/flags";
const hash := scope "std/hash";
const iter := scope "std/iter";
const list := scope "std/list";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const paths := scope "std/path";
const testing := scope "std/test";
const text := scope "std/text";

/// Past this a function no longer fits on a screen.
const FUNCTION_LINES_MAX: u32 = 100;

/// Verbs that undo each other, which stand side by side in their file.
const INVERSES: (String, String)[_] = .{
    ("create", "destroy"),
    ("open", "close"),
    ("acquire", "release"),
    ("attach", "detach"),
    ("push", "pop"),
    ("start", "stop"),
    ("encode", "decode"),
    ("begin", "end"),
    ("insert", "remove"),
    ("lock", "unlock"),
    ("watch", "unwatch"),
    ("seal", "open"),
};

/// The tag that lists the findings a project keeps, on any declaration of it, its entries written there or read from a
/// file. It may only shrink: an entry that allows more than there is fails the build. No entry silences an error.
pub const Allowlist := struct {
    entries: Slice(*Allowed);
};

pub const Allowed := struct {
    /// The check, by the name it has here.
    rule: String;
    /// The path of the scope, as an import names it.
    place: String;
    /// The declaration it stands in.
    name: String;
    count: u32 = 1;
};

const Finding := struct {
    diagnostic: meta.Diagnostic;
    span: meta.Span;
    place: String;
    name: String;
};

/// What one check found.
const Findings := struct {
    rule: String;
    /// What no entry silences, trust counts among it.
    settled: meta.Diagnostic[];
    house: Finding[];
    files: Files;
};

const Findings.create := fn(rule: String) -> Findings {
    return .{ rule, settled = .create(meta.arena()), house = .create(meta.arena()), files = Files.create() };
};

/// Memory that runs out while compiling ends the build by itself, `out_of_memory`, R-121.
const push := fn(items: *mut $T[], item: T) {
    if items.push(item) is .error(_) {
        meta.trap(.out_of_memory, "no memory is left for the findings of a check");
    }
};

/// An error, or a count for the trust section, R-341.
const Findings.add := fn(findings: *mut Findings, diagnostic: meta.Diagnostic) {
    push(&mut findings.settled, diagnostic);
};

/// A warning in the declaration `name` of the scope at `place`, which an entry may silence.
const Findings.warn := fn(
    findings: *mut Findings,
    place: String,
    name: String,
    span: meta.Span,
    message: String,
    options: meta.DiagnosticOptions = .{},
) {
    if findings.files.is_own(span.file) {
        let diagnostic := meta.Diagnostic.warning(span, message, options);
        push(&mut findings.house, .{ diagnostic, span, place, name });
    }
};

/// The files of the project, listed on the first question about one: asking is then a lookup, where `meta.files()` is
/// a scan of every file of the program, the library's among them.
const Files := struct {
    project: map.Map(String, b8);
    is_listed: b8 = false;
};

const Files.create := fn() -> Files {
    return .{ project = map.Map(String, b8).create(.{ memory = .some(meta.arena()), hashing = .fast }) };
};

/// One pass over the files of the program.
const Files.list := fn(files: *mut Files) {
    if files.is_listed {
        return;
    }
    for known in meta.files() {
        _ = files.project.get_or_put(*known, true);
    }
    files.is_listed = true;
};

const Files.is_own := fn(files: *mut Files, file: String) -> b8 {
    if text.starts_with(file, "vendor/") {
        return false;
    }
    files.list();
    return files.project.contains(file);
};

/// Whether a grant is asked for a file: the project's and its vendored packages', not the library's or a binding's.
const Files.is_held := fn(files: *mut Files, file: String) -> b8 {
    return files.is_own(file) or (text.starts_with(file, "vendor/") and not text.ends_with(file, ".ni"));
};

/// The functions of the project's own files, for a check whose findings stand there alone.
const own_functions := fn(checked: *meta.Program, files: *mut Files) -> Slice(*(*meta.Function)) {
    let mut own: (*meta.Function)[] = .create(meta.arena());
    for function in checked.functions {
        if files.is_own(function.span.file) {
            push(&mut own, function);
        }
    }
    return own.items;
};

/// Zeroed room for `count` values of `T`. A check that runs out of memory ends the build, as `push` does.
const zeroed := fn(T: type, count: u64) -> Slice(*mut T) {
    let .value(room) := meta.arena().push_slice(T, count) else {
        meta.trap(.out_of_memory, "no memory is left for the tables of a check");
    };
    return room;
};

/// What is left once the allowlist is asked.
const Findings.finish := fn(findings: *mut Findings) -> Slice(*meta.Diagnostic) {
    let is_silent := zeroed(b8, findings.house.items.count);
    for stated in meta.tagged(Allowlist) {
        for entry in stated.tag.entries {
            if entry.rule != findings.rule {
                continue;
            }
            let mut count: u32 = 0;
            for index in 0 .. findings.house.items.count {
                let found := &findings.house.items[index];
                let is_meant := found.place == entry.place and found.name == entry.name;
                if is_meant and not is_silent[index] and count < entry.count {
                    is_silent[index] = true;
                    count += 1;
                    findings.add(meta.Diagnostic.trust(found.span, .allowlisted_checks));
                }
            }
            if count < entry.count {
                let kept := f"the allowlist keeps {entry.count} of `{entry.rule}` in `{entry.name}` of `{entry.place}`";
                let message := f"{kept}, and {count} are left: it may only shrink, R-138";
                findings.add(meta.Diagnostic.error(stated.target.span, message));
            }
        }
    }
    for index in 0 .. findings.house.items.count {
        if not is_silent[index] {
            push(&mut findings.settled, findings.house.items[index].diagnostic);
        }
    }
    return findings.settled.items;
};

/// The same where only whoever wrote it can say whether the edit is right, so `nya fix` leaves it alone.
const suggestion := fn(span: meta.Span, written: String) -> meta.DiagnosticOptions {
    return .{ edits = alone(meta.Edit.of(.{ span, text = written })) };
};

/// A list of one that outlives the call.
const alone := fn(item: $T) -> Slice(*T) {
    let mut items: T[] = .create(meta.arena());
    push(&mut items, item);
    return items.items;
};

/// The one edit of a finding whose fix is certain, R-141.
const fix := fn(span: meta.Span, written: String) -> meta.DiagnosticOptions {
    return .{ edits = alone(meta.Edit.of(.{ span, text = written, applicability = .certain })) };
};

// What the checks over the call graph remember. A function has no number to index by, and no address may key a table,
// R-165, so an entry is filed under the hash of its name and scope, and `meta.same` picks it among the few that share
// it.

const ENTRY_NONE: u64 = u64.maximum;

const FunctionEntry := struct(V: type) {
    function: *meta.Function;
    value: V;
    /// The next entry filed under the same hash.
    next: u64;
};

/// A value for each function a check meets.
const FunctionTable := struct(V: type) {
    heads: map.Map(u64, u64);
    entries: FunctionEntry(V)[];
};

const FunctionTable.create := fn() -> FunctionTable($V) {
    let memory := meta.arena();
    let heads := map.Map(u64, u64).create(.{ memory = .some(memory), hashing = .fast });
    return .{ heads, entries = .create(memory) };
};

const function_key := fn(name: String, place: String) -> u64 {
    return hash.of_seeded(name, hash.of(place));
};

/// Where the entry of `function` stands, made with `default` where it has none.
const FunctionTable.position := fn(table: *mut FunctionTable($V), function: *meta.Function, default: V) -> u64 {
    let key := function_key(function.name, function.module.path);
    let head := table.heads.get(key).or(ENTRY_NONE);
    let mut position := head;
    while position != ENTRY_NONE limit none {
        let entry := &table.entries.items[position];
        if meta.same(entry.function, function) {
            return position;
        }
        position = entry.next;
    }
    let made := table.entries.items.count;
    push(&mut table.entries, .{ function, value = default, next = head });
    if table.heads.put(key, made) is .error(_) {
        meta.trap(.out_of_memory, "no memory is left for the functions of a check");
    }
    return made;
};

const FunctionTable.entry_value := fn(table: *mut FunctionTable($V), position: u64) -> *mut V {
    return &mut table.entries.items[position].value;
};

const FunctionTable.entry_function := fn(table: *FunctionTable($V), position: u64) -> *meta.Function {
    return table.entries.items[position].function;
};

/// What a search over the calls found from a function, which the next search starts from.
const Verdict := enum {
    unknown;
    /// Nothing that the calls reach has what the search looks for.
    clean;
    found;
};

const Known := struct {
    /// The search that last met the function.
    search: u32 = 0;
    /// Whether the calls from here reach nothing that is looked for, as a search that reached the function meets it.
    inside: Verdict = .unknown;
    /// The same where the search began at the function, which some searches judge more strictly than what it reaches.
    started: Verdict = .unknown;
    /// What a search that began here found.
    answer: String = "";
};

/// The searches over the calls from one function after another, each meeting every function once, and what they have
/// learnt: a search that finds nothing has seen that none of what it met reaches anything, whichever it began from.
const Memo := struct {
    known: FunctionTable(Known);
    search: u32 = 0;
    /// What the search at hand met, for it to mark them clean when it finds nothing.
    met: u64[];
    /// The calls from the function that began the search to the function it is in.
    route: (*meta.Function)[];
};

const Memo.create := fn() -> Memo {
    return .{ known = FunctionTable(Known).create(), met = .create(meta.arena()), route = .create(meta.arena()) };
};

const Memo.begin := fn(memo: *mut Memo) {
    memo.search += 1;
    memo.met.clear();
    memo.route.clear();
};

/// Whether the search has to look into `function`: it has not met it yet, and no search found it clean. The function
/// the search begins at is looked into though it is clean for a call that reaches it, where `is_start`.
const Memo.enters := fn(memo: *mut Memo, function: *meta.Function, is_start: b8) -> b8 {
    let position := memo.known.position(function, .{});
    let known := memo.known.entry_value(position);
    if (known.inside == .clean and not is_start) or known.search == memo.search {
        return false;
    }
    known.search = memo.search;
    push(&mut memo.met, position);
    return true;
};

/// Ends a search that found nothing.
const Memo.met_clean := fn(memo: *mut Memo) {
    for position in memo.met.items {
        memo.known.entry_value(*position).inside = .clean;
    }
};

/// What the searches that began at `function` found: asked before, the answer is the same, since a search begins with
/// nothing met.
const Memo.start_read := fn(memo: *mut Memo, function: *meta.Function) -> Known {
    let position := memo.known.position(function, .{});
    return *memo.known.entry_value(position);
};

const Memo.start_settle := fn(memo: *mut Memo, function: *meta.Function, found: ?String) {
    let position := memo.known.position(function, .{});
    let known := memo.known.entry_value(position);
    let .some(answer) := found else {
        known.started = .clean;
        return;
    };
    known.started = .found;
    known.answer = answer;
};

/// R-228: what stands under a directory `internal` is for the directory that holds it.
@check
const internal_imports := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("internal_imports");
    for edge in meta.imports(checked) {
        let .some(owner) := internal_owner(edge.target.path) else {
            continue;
        };
        let source := edge.source.path;
        let is_inside := owner == "" or source == owner or text.starts_with(source, f"{owner}/");
        if not is_inside {
            let home := if owner == "" { "this project" } else { owner };
            let message := f"`{edge.target.path}` is internal to `{home}`, and `{source}` stands outside of it";
            findings.add(meta.Diagnostic.error(edge.location, message));
        }
    }
    return findings.finish();
};

/// The directory over the last `internal` in a path, empty for one at the root, `.none` for a path without one.
const internal_owner := fn(path: String) -> ?String {
    if let .some(at) := text.find_last(path, "/internal/") {
        return .some(path[0 .. at]);
    }
    if let .some(owner) := text.strip_suffix(path, "/internal") {
        // The directory's own index.
        return .some(owner);
    }
    return if path == "internal" or text.starts_with(path, "internal/") { .some("") } else { .none };
};

/// R-238, an error: a scope is named after its file, `index.nl` after its directory.
@check
const scope_names := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("scope_names");
    for module in checked.scopes {
        let mut path := module.path;
        path = text.strip_suffix(path, "/index").or(path);
        let expected := if let .some(at) := text.find_last(path, "/") { path[at + 1..] } else { path };
        // A file whose name is no name, `level-1.nl`, or a program's `main` says its scope as it likes.
        if module.name != expected and meta.is_identifier(expected) and expected != "main" {
            let message := f"the scope of `{module.path}` is `{module.name}`, and its file's name is `{expected}`";
            findings.add(meta.Diagnostic.error(module.name_span, message, fix(module.name_span, expected)));
        }
    }
    return findings.finish();
};

/// R-138: a parameter that is a function comes last, so that the literal passed to it may end the call.
@check
const callbacks_last := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("callbacks_last");
    for function in checked.functions {
        let parameters := function.signature.parameters;
        let mut is_after_callback := false;
        for parameter in parameters {
            let is_callback := meta.kind(parameter.type) is .function;
            // A defaulted one, `site` above all, is left out at the call, so it may follow.
            if is_after_callback and not is_callback and parameter.default is .none {
                let message := f"`{parameter.name}` follows a function; functions are passed last";
                findings.warn(function.module.path, function.name, parameter.span, message);
            }
            is_after_callback = is_after_callback or is_callback;
        }
    }
    return findings.finish();
};

/// R-138: a `b8` that chooses what a public function does reads as `true` at the call. An enum says it there.
@check
const boolean_parameters := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("boolean_parameters");
    for function in checked.functions {
        if not function.is_public {
            continue;
        }
        for parameter in function.signature.parameters {
            if parameter.type == b8 and switches_behaviour(function, parameter.name) {
                let chosen := f"`{parameter.name}` chooses what `{function.name}` does";
                let message := f"{chosen}; take an enum, or split the function";
                findings.warn(function.module.path, function.name, parameter.span, message);
            }
        }
    }
    return findings.finish();
};

/// Whether a branch of the body tests the parameter alone. A `b8` only stored or passed on is a value like another.
const switches_behaviour := fn(function: *meta.Function, name: String) -> b8 {
    for node in meta.body(function).statements {
        if node.kind == .switch and node.children[0].kind == .name and meta.source(node.children[0]) == name {
            return true;
        }
    }
    return false;
};

@check
const function_length := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("function_length");
    for function in checked.functions {
        let lines := function.span.end_line - function.span.line + 1;
        if lines > FUNCTION_LINES_MAX {
            let message := f"`{function.name}` is {lines} lines long, over {FUNCTION_LINES_MAX}";
            findings.warn(function.module.path, function.name, function.name_span, message);
        }
    }
    return findings.finish();
};

/// R-138: `assert a and b;` cannot say which of the two broke.
@check
const assert_one_fact := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("assert_one_fact");
    for call in checked.calls(meta.check) {
        let written := call.written;
        if written.form != "assert _;" or written.operands[0].form != "_ and _" {
            continue;
        }
        let mut fixed := text.Buffer.create(meta.arena());
        facts_write(&mut fixed, written.operands[0]);
        let message := "an `assert` states one fact, so that a failure names it";
        let place := call.caller.module.path;
        findings.warn(place, call.caller.name, written.span, message, fix(written.span, fixed.view()));
    }
    return findings.finish();
};

/// `a and b and c`, which nests to the left, as `assert a; assert b; assert c;`.
const facts_write := fn(fixed: *mut text.Buffer, written: *meta.Written) {
    if written.form == "_ and _" {
        facts_write(fixed, written.operands[0]);
        fixed.write(" ").or({});
        facts_write(fixed, written.operands[1]);
        return;
    }
    fixed.write(f"assert {meta.source(written)};").or({});
};

/// R-138: of two verbs that undo each other, the second follows the first, so that who reads one sees the other.
@check
const inverse_pairs := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("inverse_pairs");
    for module in checked.scopes {
        let declared := module.declarations;
        for index in 0 .. declared.count {
            let .some((stem, inverse)) := inverse_of(declared[index].name) else {
                continue;
            };
            let undoing := f"{stem}{inverse}";
            for other in 0 .. declared.count {
                if declared[other].name != undoing {
                    continue;
                }
                // Overloads of the first stand between, and helpers no caller sees.
                let mut between: u64 = 0;
                for middle in math.min(index, other) + 1 .. math.max(index, other) {
                    if declared[middle].is_public and declared[middle].name != declared[index].name {
                        between += 1;
                    }
                }
                if between > 0 {
                    let away := f"stands {between} declarations away";
                    let message := f"`{undoing}` undoes `{declared[index].name}` and {away}";
                    findings.warn(module.path, undoing, declared[other].name_span, message);
                }
                break;
            }
        }
    }
    return findings.finish();
};

/// `File.open` is `File.` and `close`.
const inverse_of := fn(name: String) -> ?(String, String) {
    for pair in INVERSES {
        let .some(stem) := text.strip_suffix(name, pair.0) else {
            continue;
        };
        if stem == "" or text.ends_with(stem, ".") or text.ends_with(stem, "_") {
            return .some((stem, pair.1));
        }
    }
    return .none;
};

/// An entry for a check that does not exist would silence nothing and say so nowhere.
@check
const allowlist_rules := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("allowlist_rules");
    let known := meta.declarations(meta.module());
    for stated in meta.tagged(Allowlist) {
        for entry in stated.tag.entries {
            let mut is_check := false;
            for declared in known {
                let is_named := declared.name == entry.rule;
                is_check = is_check or (is_named and is_marked(meta.marks(*declared), "check"));
            }
            if not is_check {
                findings.add(meta.Diagnostic.error(stated.target.span, f"`std/check` has no check `{entry.rule}`"));
            }
        }
    }
    return findings.finish();
};

const is_marked := fn(marks: Slice(*meta.Mark), name: String) -> b8 {
    return marks |> iter.any(fn[name](mark) mark.name == name);
};

// What a requirement of the language leaves to this library.

/// R-210, an error: the case of a name shows what it holds. A type is `PascalCase`, a plain value `snake_case` or
/// `SCREAMING_CASE`, every other constant `snake_case`. The fix renames each use too.
@check
const name_shapes := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("name_shapes");
    for module in checked.scopes {
        // A `.ni` holds the names of a C header.
        if not findings.files.is_own(module.span.file) or text.ends_with(module.span.file, ".ni") {
            continue;
        }
        for declared in module.declarations {
            let path := declared.name;
            let start := if let .some(dot) := text.find_last(path, ".") { dot + 1 } else { 0 };
            let name := path[start..];
            // An operator has no case, `_` is no name, and an `@c_import` may be called as C calls it. The language's
            // own types are declared by `language/core`.
            let is_foreign := is_marked(meta.marks(*declared), "c_import") or module.path == "language/core";
            if text.contains(path, "(") or name == "_" or is_foreign {
                continue;
            }
            let shape := shape_of(*declared);
            if is_shaped(name, shape) {
                continue;
            }
            let renamed := name_shaped(name, shape);
            let message := f"`{name}` names {words_of(shape)}, whose case is `{renamed}`";
            let mut options: meta.DiagnosticOptions = .{};
            if is_free(*declared, name, renamed, shape) {
                options.edits = renames(*declared, f"{path[..start]}{renamed}", renamed);
            }
            findings.add(meta.Diagnostic.error(declared.name_span, message, options));
        }
    }
    return findings.finish();
};

/// Whether no other name of the files where the declaration stands or is used is `renamed`, or would be once it is
/// given its shape too. An overload that joined another set, or a local of that name, would change what calls mean.
const is_free := fn(declared: meta.Declaration, name: String, renamed: String, shape: NameShape) -> b8 {
    if not meta.is_identifier(renamed) or is_taken(declared.module, name, renamed, shape) {
        return false;
    }
    for use in meta.uses(declared) {
        if is_taken(use.user.module, name, renamed, shape) {
            return false;
        }
    }
    return true;
};

const is_taken := fn(within: meta.Scope, name: String, renamed: String, shape: NameShape) -> b8 {
    for bound in meta.names_bound(within) {
        if *bound != name and (*bound == renamed or name_shaped(*bound, shape) == renamed) {
            return true;
        }
    }
    return false;
};

/// The edits that give a declaration the name `path` and each use its last part, `name`.
const renames := fn(declared: meta.Declaration, path: String, name: String) -> Slice(*meta.Edit) {
    let mut edits: meta.Edit[] = .create(meta.arena());
    push(&mut edits, meta.Edit.of(.{ span = declared.name_span, text = path, applicability = .certain }));
    for use in meta.uses(declared) {
        // `.{ width }` names a field too, R-102, which keeps its name.
        let text_new := if let .some(field) := use.field { f"{field} = {name}" } else { name };
        push(&mut edits, meta.Edit.of(.{ span = use.span, text = text_new, applicability = .certain }));
    }
    return edits.items;
};

const NameShape := enum u8 {
    type;
    /// A function that makes a type is read as either.
    type_maker;
    value;
    other;
};

const shape_of := fn(declared: meta.Declaration) -> NameShape {
    return switch declared {
        case .struct(_), .union(_), .enum(_): { .type };
        case .function(function): { if function.signature.result == type { .type_maker } else { .other } };
        case .constant(constant): {
            if constant.type == type {
                .type
            } else if meta.kind(constant.type) is .function or constant.type == meta.Scope {
                .other
            } else {
                .value
            }
        };
        case _: { .other };
    };
};

const words_of := fn(shape: NameShape) -> String {
    return switch shape {
        case .type: { "a type" };
        case .value: { "a value" };
        case _: { "a function or a scope" };
    };
};

const is_shaped := fn(name: String, shape: NameShape) -> b8 {
    let mut has_lower := false;
    let mut has_upper := false;
    let mut has_bar := false;
    for byte in name.bytes() {
        has_lower = has_lower or text.is_lower(*byte);
        has_upper = has_upper or text.is_upper(*byte);
        has_bar = has_bar or *byte == '_';
    }
    let is_pascal := text.is_upper(name.bytes()[0]) and not has_bar;
    return switch shape {
        case .type: { is_pascal };
        case .type_maker: { is_pascal or not has_upper };
        case .value: { not has_upper or not has_lower };
        case .other: { not has_upper };
    };
};

/// `HTTPServer_name` as `HttpServerName` or `http_server_name`: a word starts at a `_`, at a capital after a small
/// letter or a digit, and at the last capital of a run.
const name_shaped := fn(name: String, shape: NameShape) -> String {
    let bytes := name.bytes();
    let mut shaped := text.Buffer.create(meta.arena());
    let mut starts_word := true;
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        if byte == '_' {
            starts_word = true;
            continue;
        }
        if text.is_upper(byte) and index > 0 and bytes[index - 1] != '_' {
            let follows_small := not text.is_upper(bytes[index - 1]);
            let ends_run := index + 1 < bytes.count and text.is_lower(bytes[index + 1]);
            starts_word = starts_word or follows_small or ends_run;
        }
        if shape != .type and starts_word and shaped.view() != "" {
            shaped.write("_").or({});
        }
        let is_capital := shape == .type and starts_word;
        shaped.write(char.(if is_capital { text.to_ascii_upper(byte) } else { text.to_ascii_lower(byte) })).or({});
        starts_word = false;
    }
    return shaped.view();
};

/// R-067: a loop and a recursion say how far they go. `limit none` says on purpose that nothing bounds them.
@check
const limits_stated := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("limits_stated");
    let mut recursion := Recursion.create();
    for function in own_functions(checked, &mut findings.files) {
        let place := function.module.path;
        for written in meta.written(function) {
            let is_loop := text.starts_with(written.form, "while") or text.starts_with(written.form, "loop");
            if is_loop and not text.contains(written.form, "limit") {
                let word := if text.starts_with(written.form, "while") { "while" } else { "loop" };
                let message := f"this `{word}` has no bound; write `limit iterations N`, or `limit none`";
                findings.warn(place, function.name, written.sign_span, message);
            }
        }
        if not function.has_depth_limit and recursion.is_recursive(function) {
            let message := f"`{function.name}` calls itself and says not how deep; write `limit depth N`";
            findings.warn(place, function.name, function.name_span, message);
        }
    }
    return findings.finish();
};

/// Which functions call themselves, found for all that a walk reaches at once: one does where it stands in a cycle of
/// calls that goes through no function that says how deep it may call itself. The walk is Tarjan's, over the calls
/// that each function lists.
const Recursion := struct {
    nodes: FunctionTable(Walked);
    /// The functions of the walk at hand, the last the one it is in.
    walking: u64[];
    /// The functions whose cycle is not closed yet.
    open: u64[];
    count: u32 = 0;
};

const Walked := struct {
    /// The order the walk met it in, from 1; 0 for a function not met yet.
    order: u32 = 0;
    /// The earliest order that a call from here or from below leads back to.
    low: u32 = 0;
    /// How many of its calls the walk has followed.
    calls_followed: u64 = 0;
    is_open: b8 = false;
    is_recursive: b8 = false;
};

const Recursion.create := fn() -> Recursion {
    return .{ nodes = FunctionTable(Walked).create(), walking = .create(meta.arena()), open = .create(meta.arena()) };
};

/// The walk from the first function asked covers all below it, so asking for each of those is a lookup.
const Recursion.is_recursive := fn(recursion: *mut Recursion, function: *meta.Function) -> b8 {
    let root := recursion.nodes.position(function, .{});
    if recursion.nodes.entry_value(root).order == 0 {
        recursion.walk_calls(root);
    }
    return recursion.nodes.entry_value(root).is_recursive;
};

/// `limit none`: each function is met once, and each call followed once.
const Recursion.walk_calls := fn(recursion: *mut Recursion, root: u64) {
    recursion.meet(root);
    while recursion.walking.items.count > 0 limit none {
        let top := recursion.walking.items[recursion.walking.items.count - 1];
        let function := recursion.nodes.entry_function(top);
        let walked := recursion.nodes.entry_value(top);
        if walked.calls_followed == function.callees.count {
            recursion.close(top);
            continue;
        }
        let callee := &function.callees[walked.calls_followed];
        walked.calls_followed += 1;
        recursion.follow(top, callee);
    }
};

const Recursion.meet := fn(recursion: *mut Recursion, position: u64) {
    recursion.count += 1;
    let walked := recursion.nodes.entry_value(position);
    walked.order = recursion.count;
    walked.low = recursion.count;
    walked.is_open = true;
    push(&mut recursion.walking, position);
    push(&mut recursion.open, position);
};

/// A call to a function that says how deep it may go is no part of a cycle.
const Recursion.follow := fn(recursion: *mut Recursion, caller: u64, callee: *meta.Function) {
    if callee.has_depth_limit {
        return;
    }
    let target := recursion.nodes.position(callee, .{});
    if target == caller {
        recursion.nodes.entry_value(caller).is_recursive = true;
    }
    let reached := *recursion.nodes.entry_value(target);
    if reached.order == 0 {
        recursion.meet(target);
        return;
    }
    if reached.is_open {
        let calling := recursion.nodes.entry_value(caller);
        calling.low = math.min(calling.low, reached.order);
    }
};

/// The function has no call left to follow: its cycle is closed where nothing below it leads above it.
const Recursion.close := fn(recursion: *mut Recursion, position: u64) {
    _ = recursion.walking.pop();
    let closed := *recursion.nodes.entry_value(position);
    if closed.low == closed.order {
        recursion.close_cycle(position);
    }
    if recursion.walking.items.count == 0 {
        return;
    }
    let parent := recursion.nodes.entry_value(recursion.walking.items[recursion.walking.items.count - 1]);
    parent.low = math.min(parent.low, closed.low);
};

/// Every function opened since `head` stands in one cycle with it: a function alone is one only where it calls itself.
const Recursion.close_cycle := fn(recursion: *mut Recursion, head: u64) {
    let mut start := recursion.open.items.count - 1;
    while recursion.open.items[start] != head limit none {
        start -= 1;
    }
    let is_cycle := start + 1 < recursion.open.items.count;
    for index in start .. recursion.open.items.count {
        let member := recursion.nodes.entry_value(recursion.open.items[index]);
        member.is_open = false;
        member.is_recursive = member.is_recursive or is_cycle;
    }
    recursion.open.truncate(start);
};

/// R-034: `x.or(default)` makes its default before it is called, so a call there runs even when nobody needs it.
@check
const or_defaults := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("or_defaults");
    for function in own_functions(checked, &mut findings.files) {
        for written in meta.written(function) {
            if not runs(written, "language/core", "Option.or") and not runs(written, "language/core", "Result.or") {
                continue;
            }
            let .some(default) := written.operands[1].expression else {
                continue;
            };
            if default.kind == .call and not default.is_constant {
                let message := f"`{meta.source(default)}` runs whether or not `or` needs it; \
                    `if let .some(value) := ... else` calls it only then";
                findings.warn(function.module.path, function.name, default.span, message);
            }
        }
    }
    return findings.finish();
};

const runs := fn(written: *meta.Written, place: String, name: String) -> b8 {
    let .some(callee) := written.callee else {
        return false;
    };
    return callee.name == name and callee.module.path == place;
};

/// R-034: `if let .some(v) := x { v } else { d }` is `x.or(d)`, where `d` is a literal or a name.
@check
const or_rewrites := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("or_rewrites");
    for function in own_functions(checked, &mut findings.files) {
        for written in meta.written(function) {
            if written.form != "if let _ := _ {_} else _" {
                continue;
            }
            if not is_same_as_or(written.operands[1], written.operands[3]) {
                continue;
            }
            let bound := payload_of(meta.source(written.operands[0]), ".some(");
            let kept := block_of(written.operands[2]);
            let .some(default) := block_of(written.operands[3]) else {
                continue;
            };
            if bound is .none or kept != bound {
                continue;
            }
            let shorter := f"{chained(written.operands[1])}.or({default})";
            let message := f"`{shorter}` says the same";
            findings.warn(function.module.path, function.name, written.span, message, fix(written.span, shorter));
        }
    }
    return findings.finish();
};

/// Whether `asked` is a `?T` and what the block gives a `T` that nothing can stop on the way: `or` makes it early, so
/// an index, a division or a pointer read could trap where the `if` never came to it.
const is_same_as_or := fn(asked: *meta.Written, otherwise: *meta.Written) -> b8 {
    let .some(option) := asked.expression else {
        return false;
    };
    if otherwise.operands.count != 1 or meta.generic(option.type) != Option {
        return false;
    }
    let given := otherwise.operands[0];
    let .some(default) := given.expression else {
        return false;
    };
    let is_still := (default.kind == .literal and given.operands.count == 0) or meta.is_identifier(meta.source(given));
    return is_still and default.type == meta.argument_types(option.type)[0];
};

/// `x` of `.some(x)` for the opening `.some(`.
const payload_of := fn(source: String, opening: String) -> ?String {
    let rest := text.strip_prefix(source, opening)?;
    return text.strip_suffix(rest, ")");
};

/// The one expression a block holds.
const block_of := fn(braced: *meta.Written) -> ?String {
    if braced.operands.count != 1 or braced.operands[0].expression is .none {
        return .none;
    }
    return .some(meta.source(braced.operands[0]));
};

/// An operand as the start of a chain, in parentheses where an operator would come apart.
const chained := fn(written: *meta.Written) -> String {
    let source := meta.source(written);
    return if written.form == "" { source } else { f"({source})" };
};

/// R-120: a place that expects a `Result` or a `?T` wraps what it is given, so nobody writes `.value(x)` or `.some(x)`.
@check
const wraps_written := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("wraps_written");
    for function in own_functions(checked, &mut findings.files) {
        for written in meta.written(function) {
            let .some(expected) := written.expected else {
                continue;
            };
            let opening := if meta.generic(expected) == Result {
                ".value("
            } else if meta.generic(expected) == Option {
                ".some("
            } else {
                continue;
            };
            let .some(payload) := payload_of(meta.source(written), opening) else {
                continue;
            };
            if written.operands.count != 1 {
                continue;
            }
            if wraps_alone(written.operands[0], expected) {
                let message := f"`{payload}` is wrapped here by itself";
                findings.warn(function.module.path, function.name, written.span, message, fix(written.span, payload));
            }
        }
    }
    return findings.finish();
};

/// Whether the payload means the same without its variant, whose union it then meets first. A payload that is itself
/// such a union would be taken for the whole, and `void` has no value to write.
const wraps_alone := fn(payload: *meta.Written, expected: type) -> b8 {
    let .some(value) := payload.expression else {
        return false;
    };
    let is_nested := meta.generic(value.type) == meta.generic(expected);
    return not payload.reads_expected and not is_nested and value.type != void;
};

/// R-186: the form over many is the real loop, and the form over one calls it.
@check
const batch_forms := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("batch_forms");
    let named := FunctionsNamed.create(checked);
    for batch in checked.functions {
        let .some(name) := text.strip_prefix(batch.name, "Slice.") else {
            continue;
        };
        let taken := batch.signature.parameters;
        if taken.count == 0 or meta.generic(taken[0].type) != Slice {
            continue;
        }
        let Element := meta.element_of(taken[0].type);
        let wanted := f"{type_name(Element)}.{name}";
        let mut position := named.first_position(batch.module.path, wanted);
        while position != ENTRY_NONE limit none {
            let one := named.entries.items[position].function;
            position = named.entries.items[position].next;
            if one.module.path != batch.module.path or one.name != wanted {
                continue;
            }
            if not (one.callees |> iter.any(fn[batch](callee) meta.same(callee, batch))) {
                let message := f"`{one.name}` does not call `{batch.name}`, the same over many; give it a list of one";
                findings.warn(one.module.path, one.name, one.name_span, message);
            }
        }
    }
    return findings.finish();
};

/// The functions of the program by the scope and name they stand under, each name's side by side in the order of
/// `checked.functions`.
const FunctionsNamed := struct {
    /// Where the functions under a hash of scope and name begin and end.
    chains: map.Map(u64, Chain);
    entries: NamedEntry[];
};

const Chain := struct {
    head: u64;
    last: u64;
};

const NamedEntry := struct {
    function: *meta.Function;
    /// The next function under the same hash.
    next: u64;
};

const FunctionsNamed.create := fn(checked: *meta.Program) -> FunctionsNamed {
    let memory := meta.arena();
    let mut named: FunctionsNamed = .{
        chains = map.Map(u64, Chain).create(.{ memory = .some(memory), hashing = .fast }),
        entries = .create(memory),
    };
    for function in checked.functions {
        let made := named.entries.items.count;
        push(&mut named.entries, .{ function, next = ENTRY_NONE });
        let key := function_key(function.name, function.module.path);
        let chain := named.chains.get_or_put(key, .{ head = made, last = made });
        if chain.last != made {
            named.entries.items[chain.last].next = made;
            chain.last = made;
        }
    }
    return named;
};

/// The first function filed under `place` and `name`, or `ENTRY_NONE`, where others that share the hash may follow.
const FunctionsNamed.first_position := fn(named: *FunctionsNamed, place: String, name: String) -> u64 {
    let .some(chain) := named.chains.get(function_key(name, place)) else {
        return ENTRY_NONE;
    };
    return chain.head;
};

/// The name of a type without its scope.
const type_name := fn(T: type) -> String {
    let whole := meta.type_info(T).name;
    return if let .some(dot) := text.find_last(whole, ".") { whole[dot + 1..] } else { whole };
};

/// R-193, an error: what the executable lists under `allocations_forbidden` uses no operator that allocates.
@check
const allocations := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("allocations");
    let forbidden := build.allocations_forbidden(checked);
    if forbidden.count == 0 {
        return findings.finish();
    }
    let mut is_forbidden := map.Map(String, b8).create(.{ memory = .some(meta.arena()), hashing = .fast });
    for function in checked.functions {
        let place := function.module.path;
        if not forbids_allocation(forbidden, &mut is_forbidden, place) {
            continue;
        }
        for written in meta.written(function) {
            if allocates(written) {
                let message := f"`{meta.source(written)}` allocates in `{place}`, which forbids allocation";
                findings.add(meta.Diagnostic.error(written.span, message));
            }
        }
    }
    return findings.finish();
};

/// Whether the scope at `place` forbids allocation. Its functions share the answer, which is asked once for the scope.
const forbids_allocation := fn(forbidden: Slice(*String), known: *mut map.Map(String, b8), place: String) -> b8 {
    if let .some(answer) := known.get(place) {
        return answer;
    }
    let answer := forbidden |> iter.any(fn[place](path) covers(*path, place));
    _ = known.get_or_put(place, answer);
    return answer;
};

const allocates := fn(written: *meta.Written) -> b8 {
    let .some(callee) := written.callee else {
        return false;
    };
    return is_marked(meta.marks(callee), "allocates");
};

/// Whether a path given in `build.nl`, `src/game` or `src/main.nl`, names the scope or a directory over it.
const covers := fn(path: String, place: String) -> b8 {
    return paths.contains(text.strip_suffix(path, ".nl").or(path), place);
};

/// R-204, an error: a set of flags is no choice among them, so no `switch` can go through it.
@check
const flags_switches := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("flags_switches");
    for function in checked.functions {
        for node in meta.body(function).statements {
            if node.kind == .switch and meta.generic(node.children[0].type) == flags.Flags {
                let tested := meta.source(node.children[0]);
                let message := f"`{tested}` is a set of flags, which may hold several; ask `.name in {tested}`";
                findings.add(meta.Diagnostic.error(node.span, message));
            }
        }
    }
    return findings.finish();
};

/// R-271: an operand a template takes as code runs as often as it is put somewhere.
@check
const operands_repeated := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("operands_repeated");
    for function in own_functions(checked, &mut findings.files) {
        let splices := meta.splices(function);
        for second in 0 .. splices.count {
            for first in 0 .. second {
                let earlier := &splices[first];
                let later := &splices[second];
                if earlier.operand != later.operand or later.is_in_loop or are_exclusive(earlier, later) {
                    continue;
                }
                let message := f"`{later.operand}` is put here a second time and so runs twice; bind it once";
                let mut notes: meta.Note[] = .create(meta.arena());
                push(&mut notes, .{ span = earlier.span, text = "the first time is here" });
                for call in function.callers {
                    push(&mut notes, .{ span = call.name_span, text = f"`{call.name}` uses it" });
                    break;
                }
                let options: meta.DiagnosticOptions = .{ notes = notes.items };
                findings.warn(function.module.path, function.name, later.span, message, options);
                break;
            }
        }
    }
    return findings.finish();
};

const are_exclusive := fn(left: *meta.Splice, right: *meta.Splice) -> b8 {
    for index in 0 .. math.min(left.arms.count, right.arms.count) {
        if left.arms[index].0 != right.arms[index].0 {
            return false;
        }
        if left.arms[index].1 != right.arms[index].1 {
            return true;
        }
    }
    return false;
};

/// R-279: nothing at a call shows that an `@implicit` function runs, so it costs nothing to speak of. `widen` is the
/// prelude's one exception.
@check
const implicit_costs := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("implicit_costs");
    for function in own_functions(checked, &mut findings.files) {
        let is_widen := function.name == "widen" and function.module.path == "language/core";
        if is_widen or not is_marked(function.marks, "implicit") {
            continue;
        }
        let mut cost: ?String = .none;
        for written in meta.written(function) {
            let is_loop := LOOPS |> iter.any(fn[written](word) text.starts_with(written.form, *word));
            let takes_memory := if let .some(value) := written.expression { value.is_allocator } else { false };
            if is_loop or takes_memory or allocates(written) {
                cost = .some(if is_loop { "loops" } else { "allocates" });
                break;
            }
        }
        if let .some(what) := cost {
            let message := f"`{function.name}` is `@implicit` and {what}, which no call of it shows";
            findings.warn(function.module.path, function.name, function.name_span, message);
        }
    }
    return findings.finish();
};

const LOOPS: String[_] = .{ "for", "while", "loop" };

/// R-095: a signed sum that overflows traps on the processor and wraps in a shader.
@check
const shader_overflows := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("shader_overflows");
    let mut reached: (*meta.Function)[] = .create(meta.arena());
    for function in checked.functions {
        if is_marked(function.marks, "shader") {
            push(&mut reached, function);
        }
    }
    let mut index: u64 = 0;
    while index < reached.items.count limit none {
        let function := reached.items[index];
        index += 1;
        for callee in function.callees {
            if not holds(reached.items, callee) {
                push(&mut reached, callee);
            }
        }
        for written in meta.written(function) {
            let sign := switch written.form {
                case "_ + _", "_ += _;": { "+" };
                case "_ - _", "_ -= _;": { "-" };
                case "_ * _", "_ *= _;": { "*" };
                case _: { continue; };
            };
            let left := written.operands[0];
            let right := written.operands[1];
            let .some(value) := left.expression else {
                continue;
            };
            if not is_signed(value.type) or (is_known(left) and is_known(right)) {
                continue;
            }
            let edit := if text.ends_with(written.form, ";") {
                let place := meta.source(left);
                meta.Edit.of(.{ span = written.span, text = f"{place} = {place} {sign}% {chained(right)};" })
            } else {
                meta.Edit.of(.{ span = written.sign_span, text = f"{sign}%" })
            };
            let message := f"this `{sign}` wraps in a shader and traps elsewhere; `{sign}%` wraps in both";
            let options: meta.DiagnosticOptions = .{ edits = alone(edit) };
            findings.warn(function.module.path, function.name, written.sign_span, message, options);
        }
    }
    return findings.finish();
};

const is_signed := fn(T: type) -> b8 {
    let Lane := if meta.kind(T) is .vector { meta.element_of(T) } else { T };
    return SIGNED |> iter.any(fn(N) *N == Lane);
};

const SIGNED: type[_] = .{ s8, s16, s32, s64, s128 };

const is_known := fn(operand: *meta.Written) -> b8 {
    return if let .some(expression) := operand.expression { expression.is_constant } else { false };
};

/// How many declarations of one name a call may have to choose from before nobody can say which it takes.
const OVERLOADS_MAX: u64 = 16;

@check
const overload_counts := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("overload_counts");
    let mut counts := map.Map(String, u64).create(.{ memory = .some(meta.arena()), hashing = .fast });
    for module in checked.scopes {
        let declared := module.declarations;
        counts.clear();
        for index in 0 .. declared.count {
            let count := counts.get_or_put(declared[index].name, 0);
            *count += 1;
        }
        for index in 0 .. declared.count {
            let name := declared[index].name;
            let .some(count) := counts.get_pointer(name) else {
                continue;
            };
            // The first one speaks for the set.
            if *count > OVERLOADS_MAX {
                let message := f"`{name}` has {*count} overloads, over {OVERLOADS_MAX}";
                findings.warn(module.path, name, declared[index].name_span, message);
            }
            *count = 0;
        }
    }
    return findings.finish();
};

// One spelling where two mean the same, R-138.

/// All that is written in one function of the project or, outside of them, in one of its files.
const Piece := struct {
    place: String;
    name: String;
    all: Slice(*meta.Written);
};

const pieces_of := fn(checked: *meta.Program, files: *mut Files) -> Slice(*Piece) {
    let mut pieces: Piece[] = .create(meta.arena());
    for module in checked.scopes {
        if files.is_own(module.span.file) {
            push(&mut pieces, .{ place = module.path, name = module.name, all = meta.written(*module) });
        }
    }
    for function in own_functions(checked, files) {
        push(&mut pieces, .{ place = function.module.path, name = function.name, all = meta.written(function) });
    }
    return pieces.items;
};

/// `T[N]`, never `Array(T, N)` outside of `language/core`.
@check
const arrays_spelled := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("arrays_spelled");
    for piece in pieces_of(checked, &mut findings.files) {
        if piece.place == "language/core" {
            continue;
        }
        for written in piece.all {
            if not runs(written, "language/core", "Array") or written.operands.count != 2 {
                continue;
            }
            let held := written.operands[0];
            let source := meta.source(held);
            let shorter := f"{part_spelled(held)}[{meta.source(written.operands[1])}]";
            // The counts of `T[A][B]` read from the outside in, so an array of arrays is no suffix on the inner one.
            let is_nested := runs(held, "language/core", "Array") or text.ends_with(source, "]");
            let message := if is_nested {
                f"`{meta.source(written)}` is an array of arrays, written `T[A][B]` with the outer count first"
            } else {
                f"`{meta.source(written)}` is written `{shorter}`"
            };
            let options: meta.DiagnosticOptions = if is_nested { .{} } else { fix(written.span, shorter) };
            findings.warn(piece.place, piece.name, written.span, message, options);
        }
    }
    return findings.finish();
};

const WORDED: String[_] = .{ "fn", "struct", "union", "enum" };

/// The type before a suffix, in parentheses where the suffix would bind to its end alone.
const part_spelled := fn(held: *meta.Written) -> String {
    let source := meta.source(held);
    let is_open := held.form != "" or WORDED |> iter.any(fn[source](word) text.starts_with(source, *word));
    return if is_open { f"({source})" } else { source };
};

/// `==` on an enum and `is` on a union.
@check
const comparisons_spelled := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("comparisons_spelled");
    for piece in pieces_of(checked, &mut findings.files) {
        for written in piece.all {
            if (written.form != "_ is _" and written.form != "_ == _") or not is_variant(written.operands[1]) {
                continue;
            }
            let .some(value) := written.operands[0].expression else {
                continue;
            };
            let kind := meta.kind(value.type);
            let sign := if written.form == "_ is _" and kind is .enum {
                "=="
            } else if written.form == "_ == _" and kind is .union {
                "is"
            } else {
                continue;
            };
            let asked := if sign == "is" { "a union" } else { "an enum" };
            let message := f"`{sign}` asks {asked} for `{meta.source(written.operands[1])}`";
            findings.warn(piece.place, piece.name, written.span, message, fix(written.sign_span, sign));
        }
    }
    return findings.finish();
};

/// Whether it is `.name` and nothing more.
const is_variant := fn(written: *meta.Written) -> b8 {
    let .some(name) := text.strip_prefix(meta.source(written), ".") else {
        return false;
    };
    return meta.is_identifier(name);
};

/// A loop is named by its variable, R-230, so a label stands only where it has none.
@check
const labels_spelled := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("labels_spelled");
    for piece in pieces_of(checked, &mut findings.files) {
        for written in piece.all {
            if not text.starts_with(written.form, "for:_ _ in _") {
                continue;
            }
            let label := meta.source(written.operands[0]);
            let variable := meta.source(written.operands[1]);
            if variable == "_" or not meta.is_identifier(variable) {
                continue;
            }
            let mut edits: meta.Edit[] = .create(meta.arena());
            let head := written.sign_span.until(written.operands[1].span);
            push(&mut edits, meta.Edit.of(.{ span = head, text = "for ", applicability = .certain }));
            let is_renamed := label_rename(&mut edits, written.operands[written.operands.count - 1], label, variable);
            let options: meta.DiagnosticOptions = if is_renamed { .{ edits = edits.items } } else { .{} };
            let message := f"`{variable}` names this loop already, `break {variable};`";
            findings.warn(piece.place, piece.name, written.span, message, options);
        }
    }
    return findings.finish();
};

/// Whether every jump to `label` in `part` could be given the name `variable`, which a loop inside may hide.
const label_rename := fn(edits: *mut meta.Edit[], part: *meta.Written, label: String, variable: String) -> b8 {
    if text.contains(part.form, ":_") {
        // A label inside takes the jumps of its name for itself.
        let inner := meta.source(part.operands[0]);
        if inner == variable or inner == label {
            return false;
        }
    }
    if text.starts_with(part.form, "for") {
        let binding := part.operands[if text.starts_with(part.form, "for:") { 1 } else { 0 }];
        if meta.source(binding) == variable {
            return false;
        }
    }
    if (part.form == "break _;" or part.form == "continue _;") and meta.source(part.operands[0]) == label {
        push(edits, meta.Edit.of(.{ span = part.operands[0].span, text = variable, applicability = .certain }));
    }
    for inner in part.operands {
        if not label_rename(edits, *inner, label, variable) {
            return false;
        }
    }
    return true;
};

/// `.{ ... }` and a bare literal where their type is expected, `T.{ ... }` and `T.(literal)` only where none is.
@check
const types_repeated := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("types_repeated");
    for piece in pieces_of(checked, &mut findings.files) {
        for written in piece.all {
            let .some(type_span) := written.type_span else {
                continue;
            };
            let .some(value) := written.expression else {
                continue;
            };
            let .some(expected) := written.expected else {
                continue;
            };
            if expected != value.type {
                continue;
            }
            let options := if value.kind == .conversion {
                let .some(converted) := written.operands[0].expression else {
                    continue;
                };
                if converted.kind != .literal {
                    continue;
                }
                fix(written.span, meta.source(written.operands[0]))
            } else {
                fix(type_span, "")
            };
            let message := f"`{meta.type_info(expected).name}` is expected here already";
            findings.warn(piece.place, piece.name, written.span, message, options);
        }
    }
    return findings.finish();
};

/// `for x in xs`, with `&mut` only to write.
@check
const loops_borrowing := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("loops_borrowing");
    for piece in pieces_of(checked, &mut findings.files) {
        for written in piece.all {
            if not text.starts_with(written.form, "for") {
                continue;
            }
            let first: u64 = if text.starts_with(written.form, "for:") { 1 } else { 0 };
            let walked := written.operands[first + 1];
            let body := written.operands[written.operands.count - 1];
            let is_idle := walked.form == "&mut _" and not is_written(body, meta.source(written.operands[first]));
            if walked.form != "&_" and not is_idle {
                continue;
            }
            let message := if is_idle {
                "nothing in this loop writes to what it walks, so it takes no `&mut`"
            } else {
                "a loop reads what it walks without an `&`"
            };
            let shorter := meta.source(walked.operands[0]);
            // A walk that is handed on by pointer goes on where it stopped, and by value it may start again.
            let is_certain := if let .some(value) := walked.operands[0].expression {
                is_container(value.type)
            } else {
                false
            };
            let options := if is_certain { fix(walked.span, shorter) } else { suggestion(walked.span, shorter) };
            findings.warn(piece.place, piece.name, walked.span, message, options);
        }
    }
    return findings.finish();
};

/// Whether a loop over it starts at its first item each time.
const is_container := fn(T: type) -> b8 {
    let made := meta.generic(T);
    return meta.kind(T) is .array or made == Slice or made == list.DynamicArray or made == list.Fixed;
};

/// Whether something in `part` could write through `name`. A pattern of several names is taken for written.
const is_written := fn(part: *meta.Written, name: String) -> b8 {
    if not meta.is_identifier(name) {
        return true;
    }
    if let .some(value) := part.expression and leads_from(part, name) {
        // Handed on as a pointer or a slice that writes. A receiver takes its `&mut` by itself, R-185.
        if is_writing(value.type) or is_writing(value.converted_to.or(value.type)) {
            return true;
        }
    }
    let is_store := text.ends_with(part.form, "= _;") and not text.starts_with(part.form, "let");
    if (is_store or part.form == "&mut _") and leads_from(part.operands[0], name) {
        return true;
    }
    return part.operands |> iter.any(fn[name](inner) is_written(*inner, name));
};

/// Whether `place` is `name`, `name.health`, `name[0]` or `*name`.
const leads_from := fn(place: *meta.Written, name: String) -> b8 {
    let mut source := meta.source(place);
    while let .some(rest) := text.strip_prefix(source, "*") limit none {
        source = rest;
    }
    let .some(rest) := text.strip_prefix(source, name) else {
        return false;
    };
    return rest == "" or not meta.is_identifier(f"_{rest[0 .. 1]}");
};

/// The tag that states which directories a project's parts lie in and in which order they stand, the lowest first,
/// `#check.Layers.{ order = .{ "src/base", "src/rules", "src/game" } }`, on any declaration of it, R-138.
pub const Layers := struct {
    order: Slice(*String);
};

/// A part uses what lies below it, and every file lies in one.
@check
const layers := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("layers");
    for stated in meta.tagged(Layers) {
        let order := stated.tag.order;
        for module in checked.scopes {
            if findings.files.is_own(module.span.file) and layer_of(order, module.path) is .none {
                let message := f"`{module.path}` lies in none of the layers";
                findings.warn(module.path, module.name, module.name_span, message);
            }
        }
        for edge in meta.imports(checked) {
            let .some(source) := layer_of(order, edge.source.path) else {
                continue;
            };
            let .some(target) := layer_of(order, edge.target.path) else {
                continue;
            };
            if target > source {
                let message := f"`{*order[target]}` lies above `{*order[source]}`, which may not use it";
                findings.warn(edge.source.path, edge.source.name, edge.location, message);
            }
        }
    }
    return findings.finish();
};

/// The layer whose path covers `place`, the longest where several do.
const layer_of := fn(order: Slice(*String), place: String) -> ?u64 {
    let mut found: ?u64 = .none;
    let mut longest: u64 = 0;
    for index in 0 .. order.count {
        let path := *order[index];
        if covers(path, place) and path.count > longest {
            found = .some(index);
            longest = path.count;
        }
    }
    return found;
};

// What a module may reach, R-130.

/// What these do is no effect of the module that calls them: they watch the program, and `std/atomic` crosses
/// `context.threads` only where a simulated schedule asks for it.
const INSTRUMENTS: String[_] = .{ "std/log", "std/trace", "std/profile", "std/crash", "std/allocation", "std/atomic" };

/// R-130 and R-132, errors: a module reaches the platform modules, the effect tables and the C libraries that its grant
/// in `build.nl` names. One without a grant, or with an empty one, is pure and uses only what is pure too.
@check
const grants := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("grants");
    let .some(given) := build.grants(checked) else {
        return findings.finish();
    };
    let mut walk := ImportWalk.create();
    let mut memo := Memo.create();
    let grouped := ScopeFunctions.create(checked);
    for module in checked.scopes {
        let place := module.path;
        if not findings.files.is_held(module.span.file) {
            continue;
        }
        let grant := grant_of(given, place);
        if grant is .none {
            let message := f"no grant in `build.nl` covers `{place}`, so it is pure; {closest_text(given, place)}";
            // Not `warn`, which leaves a vendored package out: what it may reach is for the project to say.
            let diagnostic := meta.Diagnostic.warning(module.name_span, message);
            push(&mut findings.house, .{ diagnostic, span = module.name_span, place, name = module.name });
        }
        let mut has_effect := false;
        for edge in meta.imports(*module) {
            let target := edge.target.path;
            if target == "std/os" or text.starts_with(target, "std/os/") {
                let message := f"`{target}` is for the platform modules of `std` alone";
                findings.add(meta.Diagnostic.error(edge.location, message));
            } else if build.is_platform(target) {
                has_effect = true;
                if not is_granted(grant, target) {
                    findings.add(meta.Diagnostic.error(edge.location, refusal(place, target), noted(grant)));
                }
            }
        }
        for function in grouped.functions_in(place) {
            for expression in meta.body(function).expressions {
                let reached := effect_of(checked, &mut memo, expression, is_pure(grant));
                has_effect = has_effect or reached is .some(_);
                if let .some(table) := reached and not is_table_granted(grant, table) {
                    let message := refusal(place, platform_of(table));
                    findings.add(meta.Diagnostic.error(expression.span, message, noted(grant)));
                }
                let .some(library) := library_of(checked, expression) else {
                    continue;
                };
                // It leaves the module pure, so it is no matter of who imports it.
                if not is_granted(grant, library) {
                    let options := library_options(grant, library);
                    findings.add(meta.Diagnostic.error(expression.span, refusal(place, library), options));
                }
            }
        }
        if has_effect {
            walk.effectful_add(place);
        }
    }
    for edge in meta.imports(checked) {
        let source := edge.source;
        let grant := grant_of(given, source.path);
        // A platform module itself was judged with the imports above.
        let is_judged := build.is_platform(edge.target.path) or not is_followed(&mut findings.files, edge.target);
        if is_judged or not is_pure(grant) or not findings.files.is_held(source.span.file) {
            continue;
        }
        if let .some(reached) := walk.effect_find(&mut findings.files, edge.target) {
            let message := f"`{source.path}` is pure, and this import leads to `{reached}`, which is not";
            findings.add(meta.Diagnostic.error(edge.location, message, noted(grant)));
        }
    }
    return findings.finish();
};

/// The grant with the longest path over `place`.
const grant_of := fn(given: Slice(*build.Grant), place: String) -> ?*build.Grant {
    let mut found: ?*build.Grant = .none;
    let mut longest: u64 = 0;
    for grant in given {
        let length := text.strip_suffix(grant.module, ".nl").or(grant.module).count;
        if covers(grant.module, place) and length >= longest {
            found = .some(grant);
            longest = length;
        }
    }
    return found;
};

/// The grant whose path shares the most with `place`, for who forgot one.
const closest_text := fn(given: Slice(*build.Grant), place: String) -> String {
    let mut closest := "there is none";
    let mut most: u64 = 0;
    for grant in given {
        let mut shared: u64 = 0;
        let bytes := grant.module.bytes();
        while shared < math.min(bytes.count, place.count) and bytes[shared] == place.bytes()[shared] limit none {
            shared += 1;
        }
        if shared >= most {
            closest = f"the closest is that of `{grant.module}`";
            most = shared;
        }
    }
    return closest;
};

const is_granted := fn(grant: ?*build.Grant, wanted: String) -> b8 {
    let .some(given) := grant else {
        return false;
    };
    return given.names |> iter.any(fn[wanted](name) build.stands_for(*name, wanted));
};

/// Whether it names no platform module. C libraries alone leave a module pure, R-130.
const is_pure := fn(grant: ?*build.Grant) -> b8 {
    let .some(given) := grant else {
        return true;
    };
    return not (given.names |> iter.any(fn(name) build.is_platform(*name)));
};

/// The engine's window and sound are the terminal of a game: they hold `context.input` and `context.output` too.
const is_table_granted := fn(grant: ?*build.Grant, table: String) -> b8 {
    if is_granted(grant, platform_of(table)) {
        return true;
    }
    let is_shared := table == "input" or table == "output";
    return is_shared and (is_granted(grant, "engine/window") or is_granted(grant, "engine/audio"));
};

/// The platform module an effect table belongs to, empty for a field of the context that is none.
const platform_of := fn(field: String) -> String {
    for pair in build.PLATFORMS {
        if pair.1 |> iter.any(fn[field](table) *table == field) {
            return pair.0;
        }
    }
    return "";
};

const refusal := fn(place: String, wanted: String) -> String {
    return f"`{place}` is not granted `{wanted}`";
};

const noted := fn(grant: ?*build.Grant) -> meta.DiagnosticOptions {
    let .some(given) := grant else {
        return .{};
    };
    let note: meta.Note = .{ span = given.names_span, text = f"the grant of `{given.module}`" };
    return .{ notes = alone(note) };
};

/// The same with the library added to the grant.
const library_options := fn(grant: ?*build.Grant, library: String) -> meta.DiagnosticOptions {
    let .some(given) := grant else {
        return .{};
    };
    let mut names := text.Buffer.create(meta.arena());
    for name in given.names {
        names.write(f"\"{*name}\", ").or({});
    }
    let wider := f".{{ {names.view()}\"{library}\" }}";
    return .{ notes = noted(grant).notes, edits = fix(given.names_span, wider).edits };
};

/// The effect table an expression reaches: the one it reads, or one that the function of `std` it calls does,
/// `is_strict` for a pure module. In another one only `std/io` counts, which hides the terminal behind `print_line`.
const effect_of := fn(checked: *meta.Program, memo: *mut Memo, expression: *meta.Expression, is_strict: b8) -> ?String {
    if let .some(field) := expression.context_field {
        return if platform_of(field) == "" { .none } else { .some(field) };
    }
    let callee := expression.callee?;
    let place := callee.module.path;
    if not text.starts_with(place, "std/") or not (is_strict or place == "std/io") {
        return .none;
    }
    return table_ask(memo, checked.function(callee));
};

/// The first effect table that the calls from `function` reach. The search from one function is made once, and what a
/// search that finds none has met is clean for the next.
const table_ask := fn(memo: *mut Memo, function: *meta.Function) -> ?String {
    let known := memo.start_read(function);
    if known.started == .clean {
        return .none;
    }
    if known.started == .found {
        return .some(known.answer);
    }
    memo.begin();
    let found := table_find(memo, function);
    if found is .none {
        memo.met_clean();
    }
    memo.start_settle(function, found);
    return found;
};

/// Without `threads`: a lock or a parallel walk inside of the library changes no result.
const table_find := fn(memo: *mut Memo, function: *meta.Function) -> ?String {
    let place := function.module.path;
    if INSTRUMENTS |> iter.any(fn[place](known) *known == place) or not memo.enters(function, false) {
        return .none;
    }
    for expression in meta.body(function).expressions {
        if let .some(field) := expression.context_field and platform_of(field) != "" and field != "threads" {
            return .some(field);
        }
    }
    for callee in function.callees {
        if let .some(table) := table_find(memo, callee) {
            return .some(table);
        }
    }
    return .none;
};

/// `c/m` for a call of an `@c_import` of `m`.
const library_of := fn(checked: *meta.Program, expression: *meta.Expression) -> ?String {
    let library := checked.function(expression.callee?).c_library?;
    return .some(f"c/{library}");
};

/// Whether the imports of a scope are followed: not those of `std`, since what is called of it is judged at the call.
const is_followed := fn(files: *mut Files, module: meta.Scope) -> b8 {
    return files.is_held(module.span.file) or text.starts_with(module.path, "engine/");
};

/// The walks over imports that look for a scope with an effect, and what they have found.
const ImportWalk := struct {
    /// The scopes that reach an effect table or a platform module themselves.
    effectful: map.Map(String, b8);
    /// The walk that last met each scope.
    met: map.Map(String, u32);
    search: u32 = 0;
    /// The scopes of the walk at hand, in the order it met them.
    queue: meta.Scope[];
    /// What the walk from a scope found: a walk begins with nothing met, so it finds the same when asked again.
    found: map.Map(String, ?String);
};

const ImportWalk.create := fn() -> ImportWalk {
    let memory := meta.arena();
    let options: map.MapOptions = .{ memory = .some(memory), hashing = .fast };
    return .{
        effectful = map.Map(String, b8).create(options),
        met = map.Map(String, u32).create(options),
        queue = .create(memory),
        found = map.Map(String, ?String).create(options),
    };
};

const ImportWalk.effectful_add := fn(walk: *mut ImportWalk, place: String) {
    _ = walk.effectful.get_or_put(place, true);
};

const ImportWalk.is_met := fn(walk: *ImportWalk, place: String) -> b8 {
    let .some(last) := walk.met.get(place) else {
        return false;
    };
    return last == walk.search;
};

const ImportWalk.met_add := fn(walk: *mut ImportWalk, place: String) {
    let last := walk.met.get_or_put(place, 0);
    *last = walk.search;
};

/// The first scope with an effect or platform module that imports lead to from `start`, itself among them.
const ImportWalk.effect_find := fn(walk: *mut ImportWalk, files: *mut Files, start: meta.Scope) -> ?String {
    if let .some(known) := walk.found.get(start.path) {
        return known;
    }
    let found := walk.import_search(files, start);
    _ = walk.found.get_or_put(start.path, found);
    return found;
};

const ImportWalk.import_search := fn(walk: *mut ImportWalk, files: *mut Files, start: meta.Scope) -> ?String {
    walk.search += 1;
    walk.queue.clear();
    walk.met_add(start.path);
    push(&mut walk.queue, start);
    let mut index: u64 = 0;
    while index < walk.queue.items.count limit none {
        let module := walk.queue.items[index];
        index += 1;
        if walk.effectful.contains(module.path) {
            return .some(module.path);
        }
        for edge in meta.imports(module) {
            let path := edge.target.path;
            if build.is_platform(path) {
                return .some(path);
            }
            if not walk.is_met(path) and is_followed(files, edge.target) {
                walk.met_add(path);
                push(&mut walk.queue, edge.target);
            }
        }
    }
    return .none;
};

/// The functions of each scope of the program, found in one pass: those of one scope lie side by side in one run.
const ScopeFunctions := struct {
    run: Slice(*mut (*meta.Function));
    /// The functions of the scope numbered `n` that stands first under its path are `run[starts[n] .. starts[n + 1]]`.
    starts: Slice(*mut u64);
    /// The number of the scope that stands first under each path.
    numbers: map.Map(String, u64);
};

const ScopeFunctions.create := fn(checked: *meta.Program) -> ScopeFunctions {
    let memory := meta.arena();
    let count := checked.scopes.count;
    let mut numbers := map.Map(String, u64).create(.{ memory = .some(memory), hashing = .fast });
    for number in 0 .. count {
        _ = numbers.get_or_put(checked.scopes[number].path, number);
    }
    // Counting sort: functions per scope, where each run begins, then every function to its place.
    let starts := zeroed(u64, count + 1);
    for function in checked.functions {
        let .some(first) := numbers.get(function.module.path) else {
            continue;
        };
        starts[first + 1] += 1;
    }
    for number in 0 .. count {
        starts[number + 1] += starts[number];
    }
    let .value(run) := memory.push_uninitialized((*meta.Function), starts[count]) else {
        meta.trap(.out_of_memory, "no memory is left for the functions of a check");
    };
    let filled := zeroed(u64, count);
    for function in checked.functions {
        let .some(first) := numbers.get(function.module.path) else {
            continue;
        };
        run[starts[first] + filled[first]] = function;
        filled[first] += 1;
    }
    return .{ run, starts, numbers };
};

const ScopeFunctions.functions_in := fn(grouped: *ScopeFunctions, place: String) -> Slice(*(*meta.Function)) {
    let .some(first) := grouped.numbers.get(place) else {
        return .{};
    };
    return grouped.run[grouped.starts[first] .. grouped.starts[first + 1]];
};

/// R-240, errors: a clause and an `assert` only ask, so leaving them out changes nothing else. Of the project's own
/// files, for nobody can mend a condition of a library they only use.
@check
const clauses_pure := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("clauses_pure");
    let mut memo := Memo.create();
    for module in checked.scopes {
        if not findings.files.is_own(module.span.file) {
            continue;
        }
        for declared in module.declarations {
            for entry in meta.clause(*declared) {
                entry_judge(&mut findings, checked, &mut memo, *entry);
            }
        }
    }
    for function in own_functions(checked, &mut findings.files) {
        for written in meta.written(function) {
            if written.form == "assert _;" and let .some(condition) := written.operands[0].expression {
                entry_judge(&mut findings, checked, &mut memo, condition);
            }
        }
    }
    return findings.finish();
};

const entry_judge := fn(findings: *mut Findings, checked: *meta.Program, memo: *mut Memo, entry: meta.Expression) {
    for call in entry.calls {
        let reason := if let .some(callee) := call.callee {
            impurity_ask(checked, memo, checked.function(callee))
        } else {
            .some("which function that is, only the run knows")
        };
        if let .some(why) := reason {
            let message := f"`{meta.source(*call)}` is not pure, as a condition is: {why}";
            findings.add(meta.Diagnostic.error(call.span, message));
        }
    }
};

/// The tag `#pure`, R-391: the result depends on the arguments alone, and the caller sees nothing else change.
pub const Pure := struct {
    /// States it for what the check cannot see into, an `@c_import` or an allocator's push. R-341 counts each.
    trusted: b8 = false;
};

/// R-391. The finding names the calls from the `#pure` function down to the first impure step.
@check
const pure_functions := fn(checked: *meta.Program) -> Slice(*meta.Diagnostic) {
    let mut findings := Findings.create("pure_functions");
    let mut memo := Memo.create();
    for entry in meta.tagged(Pure) {
        if entry.tag.trusted {
            findings.add(meta.Diagnostic.trust(entry.target.span, .trusted_pure));
            continue;
        }
        if not findings.files.is_own(entry.target.span.file) {
            // Nobody can mend a library they only use.
            continue;
        }
        let function := checked.function(entry.target);
        if let .some(reason) := impurity_judge(checked, &mut memo, function) {
            let mut route := text.Buffer.create(meta.arena());
            for step in memo.route.items {
                route.write(f"`{step.name}` calls ").or({});
            }
            let message := f"`{function.name}` is `#pure`: {route.view()}{reason}";
            findings.add(meta.Diagnostic.error(function.name_span, message));
        }
    }
    return findings.finish();
};

/// Why a search from `function` finds it impure, asked once for each function: the answer to a function asked again
/// is the same. Where `memo.route` is wanted, `impurity_judge` is the one to ask.
const impurity_ask := fn(checked: *meta.Program, memo: *mut Memo, function: *meta.Function) -> ?String {
    let known := memo.start_read(function);
    if known.started == .clean {
        return .none;
    }
    if known.started == .found {
        return .some(known.answer);
    }
    let reason := impurity_judge(checked, memo, function);
    memo.start_settle(function, reason);
    return reason;
};

/// A search from `function`, `memo.route` then holding the calls that lead to what it found. Where it finds nothing,
/// everything it met is pure from here on: any search that meets one skips it. A function judged from its own start
/// is judged more strictly than one a call reaches, so that holds for a function met by a call alone.
const impurity_judge := fn(checked: *meta.Program, memo: *mut Memo, function: *meta.Function) -> ?String {
    memo.begin();
    let reason := impurity_find(checked, memo, function);
    if reason is .none {
        memo.met_clean();
    }
    return reason;
};

/// Why `function` is not pure, `memo.route` then holding the calls that lead there. One already met is judged where it
/// was first met, so recursion ends.
const impurity_find := fn(checked: *meta.Program, memo: *mut Memo, function: *meta.Function) -> ?String {
    if not memo.enters(function, memo.route.items.count == 0) {
        return .none;
    }
    if let .some(stated) := meta.tag_find(function, Pure) and stated.trusted {
        return .none;
    }
    if function.is_c_import {
        return .some(f"`{function.name}`, a C function that is not `#pure(.{{ trusted = true })`");
    }
    // A trap ends the run and gives no result that could depend on it.
    let is_trap := function.module.path == "std/meta" and (function.name == "trap" or function.name == "check");
    if function.has_effect and not is_trap {
        return .some(f"`{function.name}`, an intrinsic with an effect");
    }
    if memo.route.items.count == 0 {
        // Only the tagged function itself: a callee may write what its caller made.
        for parameter in function.signature.parameters {
            if is_writing(parameter.type) {
                return .some(f"its parameter `{parameter.name}` lets it write");
            }
        }
    }
    let is_first := memo.route.items.count == 0;
    for place in meta.body(function).stores {
        if not may_write(place.origin, is_first) {
            return .some(f"`{function.name}` writes to `{meta.source(*place)}`, which is not its own");
        }
    }
    for expression in meta.body(function).expressions {
        if expression.kind == .assembly {
            return .some(f"`{function.name}` holds `asm`");
        }
        if let .some(field) := expression.context_field and field != "allocator" and field != "temporary" {
            return .some(f"`{function.name}` reads `context.{field}`");
        }
        let .some(callee) := expression.callee else {
            if expression.kind == .call {
                // Which function that is, only the run knows.
                return .some(f"`{function.name}` calls `{meta.source(expression.callee_written)}`, a function value");
            }
            continue;
        };
        for argument in expression.arguments {
            if is_writing(argument.type) and not may_write(argument.origin, is_first) {
                return .some(f"`{function.name}` hands `{callee.name}` a `*mut` to what is not its own");
            }
        }
        push(&mut memo.route, function);
        if let .some(reason) := impurity_find(checked, memo, checked.function(callee)) {
            return .some(reason);
        }
        _ = memo.route.pop();
    }
    return .none;
};

/// What a callee was handed was judged at the call, where it had to be its caller's own.
const may_write := fn(origin: meta.Origin, is_first: b8) -> b8 {
    return origin == .own or (origin == .handed and not is_first);
};

/// Whether who has a `T` can write to what it leads to: a `*mut`, a `Slice(*mut T)`, or a value that holds one. What
/// lies behind a `*T` is not asked, since a `*T` reads.
const is_writing := fn(T: type) -> b8 {
    if let .some(pointer) := meta.pointer(T) {
        return pointer.is_mutable;
    }
    if meta.generic(T) == Slice {
        return is_writing(meta.argument_types(T)[0]);
    }
    return switch meta.kind(T) {
        case .struct, .tuple: { meta.fields(T) |> iter.any(fn(field) is_writing(field.type)) };
        case .union: { meta.variants(T) |> iter.any(fn(variant) is_writing(variant.type)) };
        case .array, .distinct: { is_writing(meta.part_types(T)[0]) };
        case _: { false };
    };
};

/// Whether `transform` is natural from `F` to `G`, R-376: mapping before it and after it come to the same, so it moves
/// the values and never looks at them. Inside a `#test`: `check.natural(or_missing, Option, Result(_, MissingValue));`
pub const natural := fn(
    $transform: meta.Declaration,
    $F: meta.Declaration,
    $G: meta.Declaration,
    site: meta.Location = meta.caller(),
) {
    let .some(source) := context.test.source else {
        meta.trap(.assert, "`check.natural` runs inside a `#test`");
    };
    for _ in 0 .. 100 {
        let .some(value) := source.any(F(u32)) else {
            return;
        };
        // A function drawn as a table, as QuickCheck's `Fun` draws one: equal arguments give equal results.
        let key := source.draw_bits(64);
        let table := fn[key](item: u32) -> u64 { return hash.of_seeded(item, key); };
        let mapped_first := transform(value.map(table));
        let mapped_last := transform(value).map(table);
        if mapped_first != mapped_last {
            let type_text := f"{meta.type_info(F(u32)).name} to {meta.type_info(G(u64)).name}";
            let sides := f"mapped before {mapped_first:?}, after {mapped_last:?}";
            testing.fail(f"{transform.name} is not natural from {type_text}: for {value:?}, {sides}", site);
            return;
        }
    }
};

/// A property for one type with `parse` and `format`, R-234: what is written reads back as the same value.
pub const round_trip := fn(T: type, site: meta.Location = meta.caller())
requires T: Formattable and T: Equatable
{
    let .some(source) := context.test.source else {
        meta.trap(.assert, "`check.round_trip` runs inside a `#test`");
    };
    for _ in 0 .. 100 {
        let .some(value) := source.any(T) else {
            return;
        };
        let written := f"{value}";
        let read := T.parse(written);
        let .value(again) := read else {
            testing.fail(f"{value:?} writes `{written}`, which does not read back", site);
            return;
        };
        if again != value {
            testing.fail(f"{value:?} writes `{written}`, which reads back as {again:?}", site);
            return;
        }
    }
};

const ROUND_TRIPS := meta.members(.{ "parse", "format" });

/// R-234 asks this of every type that attaches both, with no test naming it.
#test
const every_type_reads_what_it_writes := fn() {
    unroll for T in ROUND_TRIPS {
        round_trip(T);
    }
};
