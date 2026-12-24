//! The commands every program with a console has: what is open, how much memory, how fast, what was logged, the
//! variables, scripts and the time of the program. A module's own commands stand in that module.
scope builtin;

const allocation := scope "std/allocation";
const arena := scope "std/arena";
const calls := scope "std/console/call";
const commands := scope "std/console/command";
const complete := scope "std/console/complete";
const crash := scope "std/crash";
const error := scope "std/error";
const file := scope "std/file";
const follows := scope "std/console/follow";
const io := scope "std/io";
const iter := scope "std/iter";
const laws := scope "std/test/invariant";
const line := scope "std/console/line";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const memory := scope "std/memory";
const meta := scope "std/meta";
const names := scope "std/console/name";
const profile := scope "std/profile";
const shell := scope "std/console/shell";
const text := scope "std/text";
const time := scope "std/time";
const trace := scope "std/trace";
const variables := scope "std/console/variable";

/// The most rows a command answers, so that an answer stays one a person or an agent reads.
const ROWS_MAX: u64 = 256;
/// Of a script a command reads.
const SCRIPT_BYTES_MAX: u64 = 65536;
/// The longest trace a command records. It ends by itself, whoever began it.
const TRACE_SECONDS_MAX: u32 = 300;
const TRACE_EVENTS_MAX: u64 = 1048576;

// Help.

/// Lists the commands, or shows one, or those that fit a word.
#commands.Command.{ effect = .reads, aliases = .{ "commands" }, role = .everyone, section = "console" }
const help := fn(call: *mut calls.Call, name: ?complete.CommandName = .none) -> Result(void, error.Error) {
    if let .some(wanted) := name {
        if let .some(command) := commands.find(wanted.name) and call.console.allows(call.caller, .command(command)) {
            return command_write(call, command);
        }
        let found := complete.search(call.console, call.caller, wanted.name, call.memory)!;
        if found.count == 0 {
            return .error(error.create(.unknown_command, "no command you may run fits this"));
        }
        for row in found {
            call.out.write(f"{row.command.name:<24} {first_line(row.command.documentation)}\n")!;
        }
        return;
    }
    let mut sections: list.DynamicArray(String) = .create(call.memory);
    for command in commands.INFORMATION {
        let is_new := not (sections.items |> iter.any(fn[command](held) *held == command.section));
        if is_new and is_listed(call, command) {
            sections.push(command.section)!;
        }
    }
    for section in sections.items {
        call.out.write(f"{*section}\n")!;
        for command in commands.INFORMATION {
            if command.section == *section and is_listed(call, command) {
                call.out.write(f"  {command.name:<24} {first_line(command.documentation)}\n")!;
            }
        }
    }
};

const is_listed := fn(call: *calls.Call, command: *commands.Information) -> b8 {
    return not command.hidden and call.console.allows(call.caller, .command(command));
};

const command_write := fn(call: *mut calls.Call, command: *commands.Information) -> Result(void, error.Error) {
    call.out.write(command.form.help())!;
    call.out.write(f"\neffect: {command.effect}, role: {command.role}\n")!;
    if command.aliases.count > 0 {
        call.out.write("also:")!;
        for alias in command.aliases {
            call.out.write(f" {*alias}")!;
        }
        call.out.write("\n")!;
    }
    call.out.write(f"at {command.site.file}:{command.site.line}\n")!;
};

const first_line := fn(documentation: String) -> String {
    let (first, _) := text.cut(documentation, '\n').or((documentation, ""));
    return first;
};

// What is open.

/// `#12`, the number `live` shows, or 12.
pub const ObjectNumber := struct {
    sequence: u64;
};

pub const ObjectNumber.parse := fn(source: String) -> Result(ObjectNumber, union { no_number; }) {
    let digits := text.strip_prefix(source, "#").or(source);
    return .value(.{ sequence = u64.parse(digits).or_error(.no_number)! });
};

pub const KindName := struct {
    name: String;
};

pub const KindName.parse := fn(source: String) -> Result(KindName, union { no_name; }) {
    return if source.count == 0 { .error(.no_name) } else { .value(.{ name = source }) };
};

pub const KindName.candidates := fn(found: *mut names.Candidates) {
    for entry in context.live.walk() {
        found.offer(entry.kind.name);
    }
};

const NumberRow := struct {
    name: String;
    unit: String;
    value: ?u64;
    peak: ?u64;
    capacity: ?u64;
};

const ObjectRow := struct {
    number: u64;
    kind: String;
    name: String;
    state: String;
    file: String;
    line: u32;
    failure: String;
    failures: u64;
    numbers: Slice(*NumberRow);
};

const object_row := fn(entry: *live.Resource, into: *mut arena.Arena) -> Result(ObjectRow, arena.OutOfMemory) {
    let mut numbers: list.DynamicArray(NumberRow) = .create(into);
    for (number, reading) in entry.kind.numbers |> iter.zip(entry.readings[..entry.kind.numbers.count]) {
        numbers.push(
            .{
                name = number.name,
                unit = f"{number.unit}",
                value = if reading.is_known { .some(reading.value) } else { .none },
                peak = if reading.is_known { .some(reading.peak) } else { .none },
                capacity = if reading.capacity > 0 { .some(reading.capacity) } else { .none },
            },
        )!;
    }
    return .value(
        .{
            number = entry.sequence,
            kind = entry.kind.name,
            // The entry is a copy that ends with the walk's step.
            name = arena.print(into, entry.name())!,
            state = entry.state_name(),
            file = entry.site.file,
            line = entry.site.line,
            failure = arena.print(into, entry.failure())!,
            failures = entry.failures,
            numbers = numbers.items,
        },
    );
};

/// Lists what is open in the program, all of it or one kind: `live socket`.
#commands.Command.{ name = "live", role = .operator, effect = .reads, section = "inspect" }
const live_list := fn(call: *mut calls.Call, kind: ?KindName = .none) -> Result(void, error.Error) {
    let wanted: ?String = if let .some(named) := kind { .some(named.name) } else { .none };
    let mut rows: list.DynamicArray(ObjectRow) = .create(call.memory);
    let mut left_out: u64 = 0;
    for entry in context.live.walk(.{ kind = wanted }) {
        if rows.items.count == ROWS_MAX {
            left_out += 1;
            continue;
        }
        call.out.write(f"{entry}\n")!;
        rows.push(object_row(&entry, call.memory)!)!;
    }
    if left_out > 0 {
        call.out.write(f"and {left_out} more, name a kind to see them\n")!;
    }
    call.data_set(&rows.items)!;
};

/// Counts what is open by kind.
#commands.Command.{ role = .operator, effect = .reads, section = "inspect" }
const kinds := fn(call: *mut calls.Call) -> Result(void, error.Error) {
    const Row := struct {
        kind: String;
        count: u64;
    };
    let mut rows: list.DynamicArray(Row) = .create(call.memory);
    for entry in context.live.walk() {
        let name := entry.kind.name;
        if let .some(row) := rows.items |> iter.find(fn[name](held) held.kind == name) {
            row.count += 1;
        } else {
            rows.push(.{ kind = name, count = 1 })!;
        }
    }
    for row in rows.items {
        call.out.write(f"{row.count:>6}  {row.kind}\n")!;
    }
    call.data_set(&rows.items)!;
};

/// Shows one open object with its numbers, its links and the calls that opened it: `object #12`.
#commands.Command.{ role = .operator, effect = .reads, section = "inspect" }
const object := fn(call: *mut calls.Call, number: ObjectNumber) -> Result(void, error.Error) {
    let .some(entry) := follows.object_find(number.sequence) else {
        return .error(error.create(.no_object, f"nothing open has the number #{number.sequence}"));
    };
    call.out.write(f"{entry}\n")!;
    call.out.write(f"opened {context.clock.elapsed() - entry.opened} ago by thread {entry.thread}\n")!;
    for (name, other) in entry.kind.links |> iter.zip(entry.links[..entry.kind.links.count]) {
        if let .some(linked) := context.live.read(*other) {
            call.out.write(f"{*name}: {linked}\n")!;
        }
    }
    call.out.write(f"{context.live.stack_read(entry.object)}")!;
    call.data_set(&object_row(&entry, call.memory)!)!;
};

/// Starts the peak of every number again from what it is now.
#commands.Command.{ role = .operator, effect = .changes, section = "inspect" }
const peaks_reset := fn() {
    context.live.peak_reset();
};

/// Lists what was released twice, with both places.
#commands.Command.{ role = .operator, effect = .reads, section = "inspect" }
const double_releases := fn(call: *mut calls.Call) -> Result(void, error.Error) {
    for index in 0 .. context.live.double_release_count {
        if let .some(release) := context.live.double_release_read(index) {
            let kind := if let .some(known) := release.kind { known.name } else { "?" };
            call.out.write(f"{kind} {release.name()}: {release.second.file}:{release.second.line}")!;
            if let .some(first) := release.first {
                call.out.write(f", first {first.file}:{first.line}")!;
            }
            call.out.write("\n")!;
        }
    }
};

// Numbers.

pub const MetricName := struct {
    name: String;
};

pub const MetricName.parse := fn(source: String) -> Result(MetricName, union { no_name; }) {
    return if source.count == 0 { .error(.no_name) } else { .value(.{ name = source }) };
};

pub const MetricName.candidates := fn(found: *mut names.Candidates) {
    let mut index: u64 = 0;
    while let .some(metric) := context.live.metric_read(index) limit iterations live.METRICS_MAX {
        found.offer(metric.name);
        index += 1;
    }
};

/// Shows what the program counts and measures, all or those whose name begins so: `metrics http.`.
#commands.Command.{ role = .operator, effect = .reads, section = "inspect" }
const metrics := fn(call: *mut calls.Call, prefix: ?MetricName = .none) -> Result(void, error.Error) {
    const Row := struct {
        name: String;
        kind: String;
        records: u64;
        total: u64;
        sum: f64;
        last: f64;
        least: f64;
        most: f64;
    };
    let wanted := if let .some(named) := prefix { named.name } else { "" };
    let mut rows: list.DynamicArray(Row) = .create(call.memory);
    let mut index: u64 = 0;
    while let .some(metric) := context.live.metric_read(index) limit iterations live.METRICS_MAX {
        index += 1;
        if text.starts_with(metric.name, wanted) {
            call.out.write(f"{metric}\n")!;
            rows.push(
                .{
                    name = metric.name,
                    kind = f"{metric.kind}",
                    records = metric.records,
                    total = metric.total,
                    sum = metric.sum,
                    last = metric.last,
                    least = metric.least,
                    most = metric.most,
                },
            )!;
        }
    }
    call.data_set(&rows.items)!;
};

/// What `follow` may name: a variable, a metric or an open object.
pub const FollowName := struct {
    name: String;
};

pub const FollowName.parse := fn(source: String) -> Result(FollowName, union { no_name; }) {
    return if source.count == 0 { .error(.no_name) } else { .value(.{ name = source }) };
};

pub const FollowName.candidates := fn(found: *mut names.Candidates) {
    complete.VariableName.candidates(found);
    MetricName.candidates(found);
};

/// Says a variable, a metric or an object each time it is another: `follow http.requests`, `follow #12`.
#commands.Command.{ role = .operator, effect = .reads, section = "inspect" }
const follow := fn(call: *mut calls.Call, name: FollowName) -> Result(void, error.Error) {
    call.console.follow(call.caller, name.name)!;
};

/// Ends what `follow` began for you, one name or all.
#commands.Command.{ role = .operator, effect = .reads, section = "inspect" }
const unfollow := fn(call: *mut calls.Call, name: ?FollowName = .none) -> Result(void, error.Error) {
    if let .some(wanted) := name {
        if not call.console.unfollow(call.caller, wanted.name) {
            return .error(error.create(.unknown_name, "you follow nothing of this name"));
        }
        return;
    }
    call.out.write(f"{call.console.unfollow_all(call.caller)} followed no longer")!;
};

// Variables.

/// Lists the variables with their values, all or those whose name begins so.
#commands.Command.{ name = "variables", role = .operator, effect = .reads, section = "variables" }
const variables_list := fn(call: *mut calls.Call, prefix: ?complete.VariableName = .none) -> Result(void, error.Error) {
    let wanted := if let .some(named) := prefix { named.name } else { "" };
    for variable in variables.INFORMATION {
        if text.starts_with(variable.name, wanted) and call.console.allows(call.caller, .variable(variable)) {
            call.out.write(f"{variable.name} = ")!;
            _ = variables.read(call.console, call.caller, variable.name, call.out)!;
            let writes := if variable.is_fixed { "read only" } else { variable.expected };
            call.out.write(f"  ({writes})\n")!;
        }
    }
};

/// Shows a variable, or every field of one: `get graphics.shadows`.
#commands.Command.{ role = .operator, effect = .reads, section = "variables" }
const get := fn(call: *mut calls.Call, name: complete.VariableName) -> Result(void, error.Error) {
    if not variables.read(call.console, call.caller, name.name, call.out)! {
        return .error(error.create(.unknown_variable, "there is no such variable for you, `variables` lists them"));
    }
};

/// Sets a variable: `set graphics.shadows.distance 40`.
#commands.Command.{ role = .operator, effect = .changes, section = "variables", is_secret = .some(set_secret) }
const set := fn(
    call: *mut calls.Call,
    name: complete.VariableName,
    value: Slice(*String),
) -> Result(void, error.Error) {
    // The old text goes back to its heap while the new one is set, so what it was is written down before.
    let mut before := io.Writer.into(call.memory);
    _ = variables.read(call.console, call.caller, name.name, &mut before)!;
    let written := variables.write(call.console, call.caller, name.name, value, call.console.texts());
    if let .error(failure) := written {
        return .error(error.create(.not_set, f"{failure}"));
    }
    call.out.write(f"{name.name} = ")!;
    _ = variables.read(call.console, call.caller, name.name, call.out)!;
    call.out.write(f", was {before.written()}")!;
};

const set_secret := fn(parameter: String, value: String) -> b8 {
    return parameter == "name" and variables.is_secret_name(value);
};

// Logging.

/// Shows how much is logged, as a whole and by module.
#commands.Command.{ role = .operator, effect = .reads, section = "log" }
const log_levels := fn(call: *mut calls.Call) -> Result(void, error.Error) {
    call.out.write(f"{*context.logger.levels}")!;
};

/// Sets how much is logged, as a whole and by module: `log_level info,net=debug`.
#commands.Command.{ role = .operator, effect = .changes, section = "log" }
const log_level := fn(call: *mut calls.Call, levels: String) -> Result(void, error.Error) {
    context.logger.levels.set(levels)!;
    call.out.write(f"{*context.logger.levels}")!;
};

/// Shows the last lines of the log, those of a level and above. The program offers the `log.History` it logs into.
#commands.Command.{ name = "log", role = .operator, effect = .reads, aliases = .{ "logs" }, section = "log" }
const log_lines := fn(call: *mut calls.Call, count: u32 = 40, level: log.Level = .trace) -> Result(void, error.Error) {
    let history := call.offered(log.History)!;
    let wanted := math.min(u64.(count), ROWS_MAX);
    // From the newest back, to find where the wanted ones begin.
    let mut start := history.entries_count;
    let mut found: u64 = 0;
    for _ in 0 .. history.entries.count {
        if start == 0 or found == wanted {
            break;
        }
        let .some(entry) := history.read(start - 1) else {
            break;
        };
        // An older one that was overwritten reads as a later one.
        if entry.sequence != start - 1 {
            break;
        }
        start -= 1;
        if meta.enum_value(entry.line.level) >= meta.enum_value(level) {
            found += 1;
        }
    }
    let mut next := start;
    for _ in 0 .. history.entries.count {
        let .some(entry) := history.read(next) else {
            break;
        };
        next = entry.sequence + 1;
        if meta.enum_value(entry.line.level) >= meta.enum_value(level) {
            call.out.write(f"{entry.at.readable()} [{entry.thread}] {entry.line}\n")!;
        }
    }
};

// Traces and profiles.

/// Starts to record a trace into a file, until `trace_stop`, a number of frames or its seconds end it.
#commands.Command.{ role = .operator, effect = .changes, section = "trace" }
const trace_start := fn(
    call: *mut calls.Call,
    name: String,
    frames: ?u64 = .none,
    seconds: u32 = 10,
) -> Result(void, error.Error) {
    if seconds == 0 or seconds > TRACE_SECONDS_MAX {
        return .error(error.create(.out_of_range, f"a trace takes from 1 to {TRACE_SECONDS_MAX} seconds"));
    }
    let path := call.path_new(name)!;
    trace.capture_start(path, .{ frames, events_max = TRACE_EVENTS_MAX })!;
    call.console.trace_limit(time.seconds(seconds));
    call.out.write(f"recording into {path} for at most {seconds} seconds")!;
};

/// Ends the trace and says how much it holds.
#commands.Command.{ role = .operator, effect = .changes, section = "trace" }
const trace_stop := fn(call: *mut calls.Call) -> Result(void, error.Error) {
    let captured := trace.capture_stop()!;
    call.console.trace_limit_end();
    call.out.write(f"{captured.events_count} events, {captured.dropped_count} dropped")!;
};

/// Shows where the time goes, span by span.
#commands.Command.{ name = "profile", role = .operator, effect = .reads, section = "trace" }
const profile_show := fn(call: *mut calls.Call, order: profile.Ranking = .own) -> Result(void, error.Error) {
    context.profiler.write(call.out, order)!;
};

/// Shows the last spans that ended on this thread.
#commands.Command.{ role = .operator, effect = .reads, section = "trace" }
const spans := fn(call: *mut calls.Call, count: u32 = 40) -> Result(void, error.Error) {
    context.profiler.recent_write(call.out, math.min(u64.(count), ROWS_MAX))!;
};

/// Writes the profile as a flame graph into a file.
#commands.Command.{ role = .operator, effect = .changes, section = "trace" }
const flame_graph := fn(call: *mut calls.Call, name: String) -> Result(void, error.Error) {
    let path := call.path_new(name)!;
    profile.flame_graph_write(path)!;
    call.attach(path, "image/svg+xml")!;
    call.out.write(f"wrote {path}")!;
};

// Memory.

/// Reports the memory: what is live, who holds the most, and what is nearest to its bound.
#commands.Command.{ name = "memory", role = .operator, effect = .reads, section = "memory" }
const memory_report := fn(call: *mut calls.Call, count: u32 = 20) -> Result(void, error.Error) {
    let totals := context.allocations.totals();
    let live_size := allocation.Size.(totals.live_bytes);
    call.out.write(f"live {live_size} in {totals.live_count} allocations from {totals.sites_count} places\n")!;
    call.out.write(f"allocated {allocation.Size.(totals.total_bytes)} in {totals.total_count}\n")!;
    if totals.leaked_bytes > 0 or totals.refused_count > 0 {
        call.out.write(f"leaked {allocation.Size.(totals.leaked_bytes)}, refused {totals.refused_count}\n")!;
    }
    if not allocation.IS_TRACKED {
        call.out.write("this build does not count allocations by place\n")!;
    }
    sites_write(call, u64.(count), .live_bytes)!;
    ceilings_write(call, u64.(count))!;
    call.data_set(&totals)!;
};

/// Lists the places that allocate.
#commands.Command.{ role = .operator, effect = .reads, section = "memory" }
const allocations := fn(
    call: *mut calls.Call,
    count: u32 = 20,
    order: allocation.Ranking = .live_bytes,
) -> Result(void, error.Error) {
    sites_write(call, u64.(count), order)!;
};

const sites_write := fn(call: *mut calls.Call, count: u64, order: allocation.Ranking) -> Result(void, error.Error) {
    let room := call.memory.push_slice(allocation.Tally, math.min(count, ROWS_MAX))!;
    for site in context.allocations.sites(room, order) {
        let live_size := allocation.Size.(site.live_bytes);
        let peak_size := allocation.Size.(site.peak_bytes);
        call.out.write(f"{live_size} live, {peak_size} peak, {site.total_count} times")!;
        call.out.write(f"  {site.name.view()} {site.site.file}:{site.site.line}\n")!;
    }
};

/// Lists the bounds of the program, the fullest first.
#commands.Command.{ role = .operator, effect = .reads, section = "memory" }
const ceilings := fn(call: *mut calls.Call, count: u32 = 20) -> Result(void, error.Error) {
    ceilings_write(call, u64.(count))!;
};

const ceilings_write := fn(call: *mut calls.Call, count: u64) -> Result(void, error.Error) {
    let room := call.memory.push_slice(memory.Ceiling, math.min(count, memory.CEILINGS_MAX))!;
    for ceiling in memory.rank(room) {
        let share := ceiling.pressure() * 100.0;
        call.out.write(f"{share:.1}%  {ceiling.kind} {ceiling.name.view()} {ceiling.number}: ")!;
        call.out.write(f"{ceiling.reading.value} of {ceiling.reading.capacity}, {ceiling.bound}\n")!;
    }
};

// What must hold, and what did not.

/// Lists the program's invariants with how often each was checked and broke.
#commands.Command.{ role = .operator, effect = .reads, section = "inspect" }
const invariants := fn(call: *mut calls.Call) -> Result(void, error.Error) {
    for law in laws.statistics_read(call.memory)! {
        call.out.write(f"{law.name}: {law.checks} checks, {law.violations} broken, slowest {law.slowest}\n")!;
        if law.violations > 0 {
            call.out.write(f"  {laws.failure_text(law)}\n")!;
        }
    }
};

/// Lists the reports of earlier crashes, or shows one by its number in that list.
#commands.Command.{ role = .operator, effect = .reads, section = "inspect" }
const crashes := fn(call: *mut calls.Call, number: ?u32 = .none) -> Result(void, error.Error) {
    let reports := crash.reports(call.memory)!;
    if let .some(wanted) := number {
        let .some(path) := reports |> iter.enumerate() |> iter.find(fn[wanted](entry) entry.0 == u64.(wanted)) else {
            return .error(error.create(.no_report, f"there are {reports.count} reports"));
        };
        call.out.write(crash.report_read(*path.1, call.memory)!)!;
        return;
    }
    for (index, path) in reports |> iter.enumerate() {
        call.out.write(f"{index}  {*path}\n")!;
    }
};

// Scripts and bindings.

/// Runs the commands of a file, one a tick, with the rights of who asks. The first that fails ends it.
#commands.Command.{ role = .operator, effect = .changes, aliases = .{ "exec" }, section = "console" }
const script := fn(call: *mut calls.Call, name: String) -> Result(void, error.Error) {
    let path := call.path(name)!;
    let size := file.information(path)!.size_bytes;
    if size > SCRIPT_BYTES_MAX {
        return .error(error.create(.too_long, f"a script has at most {SCRIPT_BYTES_MAX} bytes"));
    }
    let bytes := file.read_all(path, call.memory)!;
    let source := text.from_utf8(bytes)!;
    let count := call.console.script(path, source, .{ caller = *call.caller })!;
    call.out.write(f"{count} commands")!;
};

/// Ties a line to a key by the name the program calls it: `bind f3 live`. Whoever presses it runs it with their rights.
#commands.Command.{ effect = .changes, section = "console", is_remote = false, is_secret = .some(bind_secret) }
const bind := fn(call: *mut calls.Call, key: String, words: Slice(*String)) -> Result(void, error.Error) {
    call.console.bind(key, line.of_words(words, call.memory)!)!;
};

const bind_secret := fn(parameter: String, value: String) -> b8 {
    return parameter == "words" and commands.is_secret_line(value);
};

/// Unties a key.
#commands.Command.{ effect = .changes, section = "console", is_remote = false }
const unbind := fn(call: *mut calls.Call, key: String) -> Result(void, error.Error) {
    if not call.console.unbind(key) {
        return .error(error.create(.unknown_key, "nothing is bound to this key"));
    }
};

/// Lists the bound keys and conditions.
#commands.Command.{ role = .operator, effect = .reads, section = "console" }
const bindings := fn(call: *mut calls.Call) -> Result(void, error.Error) {
    for index in 0 .. shell.BINDINGS_MAX {
        let .some(bound) := call.console.binding_at(call.caller, index, call.memory)! else {
            continue;
        };
        let how := if bound.has_condition { "on its condition" } else { "on its key" };
        let shown := bound.line.or("(not for you)");
        call.out.write(f"{bound.name:<16} {shown}  ({how})\n")!;
    }
};

/// Shows words, for a script.
#commands.Command.{ role = .operator, effect = .reads, section = "console" }
const echo := fn(call: *mut calls.Call, words: Slice(*String)) -> Result(void, error.Error) {
    call.out.write(line.joined(words, call.memory)!)!;
};

/// Waits a number of ticks before it answers, which holds up a script.
#commands.Command.{ role = .operator, effect = .reads, section = "console" }
const wait := fn(call: *mut calls.Call, ticks: u32 = 1) -> Result(void, error.Error) {
    if ticks == 0 {
        return;
    }
    let left := call.memory.push(u32)!;
    *left = ticks;
    call.hold(.{ state = .some(meta.any(left)), step = waited, ticks_max = u64.(ticks) + 1 });
};

const waited := fn(state: ?meta.Any, _: *mut calls.Call) -> Result(b8, error.Error) {
    if let .some(held) := state and let .some(left) := meta.cast_mut(u32, held) {
        *left -= 1;
        return .value(*left == 0);
    }
    return .value(true);
};

// The time of the program, where it has one of its own.

/// What a program with frames offers for `pause`, `resume`, `step` and `rewind`: `console.offer(&mut time)`. What it
/// cannot do stays `.none`, and the command says so.
pub const Time := struct {
    state: ?meta.Any = .none;
    pause_set: ?fn(state: ?meta.Any, is_paused: b8) -> Result(void, error.Error) = .none;
    /// Goes on by so many frames and stands still again.
    step: ?fn(state: ?meta.Any, frames: u64) -> Result(void, error.Error) = .none;
    /// Goes back by so many frames, and gives the frame it stands at.
    rewind: ?fn(state: ?meta.Any, frames: u64) -> Result(u64, error.Error) = .none;
    /// How fast it goes, 1 for as fast as the clock.
    scale_set: ?fn(state: ?meta.Any, scale: f64) -> Result(void, error.Error) = .none;
};

const not_offered := fn(what: String) -> error.Error {
    return error.create(.not_offered, f"this program cannot {what}");
};

/// Stops the program's time. The console goes on.
#commands.Command.{ role = .operator, effect = .changes, section = "time" }
const pause := fn(call: *mut calls.Call) -> Result(void, error.Error) {
    let offered := call.offered(Time)!;
    let act := offered.pause_set.or_error(not_offered("pause"))!;
    act(offered.state, true)!;
};

/// Lets the program's time go on.
#commands.Command.{ role = .operator, effect = .changes, section = "time" }
const resume := fn(call: *mut calls.Call) -> Result(void, error.Error) {
    let offered := call.offered(Time)!;
    let act := offered.pause_set.or_error(not_offered("pause"))!;
    act(offered.state, false)!;
};

/// Goes on by a number of frames and stands still again.
#commands.Command.{ role = .operator, effect = .changes, section = "time" }
const step := fn(call: *mut calls.Call, frames: u32 = 1) -> Result(void, error.Error) {
    let offered := call.offered(Time)!;
    let act := offered.step.or_error(not_offered("step"))!;
    act(offered.state, u64.(frames))!;
};

/// Goes back by a number of frames.
#commands.Command.{ role = .operator, effect = .changes, section = "time" }
const rewind := fn(call: *mut calls.Call, frames: u32 = 60) -> Result(void, error.Error) {
    let offered := call.offered(Time)!;
    let act := offered.rewind.or_error(not_offered("step back"))!;
    let frame := act(offered.state, u64.(frames))!;
    call.out.write(f"at frame {frame}")!;
};

/// Sets how fast the program's time goes, from 0.01 to 100.
#commands.Command.{ role = .operator, effect = .changes, section = "time" }
const time_scale := fn(call: *mut calls.Call, scale: f64) -> Result(void, error.Error) {
    let is_fit := scale >= 0.01 and scale <= 100.0;
    if not is_fit {
        return .error(error.create(.out_of_range, "the scale is from 0.01 to 100"));
    }
    let offered := call.offered(Time)!;
    let act := offered.scale_set.or_error(not_offered("change its speed"))!;
    act(offered.state, scale)!;
};
