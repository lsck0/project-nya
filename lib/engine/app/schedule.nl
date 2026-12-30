//! The systems of a program: every function tagged `#app.System`, in the order its phase runs them, with what each cost.
//! There is no list to keep. A module that is imported brings its systems, and one that is not brings none.
scope schedule;

const app := scope "engine/app";
const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const flags := scope "std/flags";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const meta := scope "std/meta";
const slice := scope "std/slice";
const text := scope "std/text";
const time := scope "std/time";
const window := scope "engine/window";

pub const SYSTEMS_MAX: u64 = 256;
/// The changes that may wait for a phase to be over.
pub const CHANGES_MAX: u64 = 64;

/// When in a program's life a system runs, in this order.
///
/// The display starts and the first window opens before `device_open`, and both close after `device_close`. The three
/// phases that open are undone in reverse, `stop`, `asset_close`, `device_close`, each over its systems in reverse order.
/// That holds also when a system of an opening phase fails: what opened before it is closed, and `app.run` returns the
/// failure.
pub const Phase := enum u8 {
    /// Once: the GPU module opens the device and claims the windows that are open, `window.walk()`. A window opened later
    /// is claimed through `#window.Opened`.
    device_open;
    /// Once: the asset module starts its loaders, with the device there to upload to.
    asset_open;
    /// Once: the program's own and every other module's, with the window, the device and the assets there.
    start;
    /// Once a frame, before the events, with the time since the last one.
    frame;
    /// Once a fixed step, none to several a frame, after the events. All of the simulation, and nothing else, is here.
    tick;
    /// Once a frame, before the first `draw` system: the asset module uploads what has loaded, and the GPU module takes
    /// the frame.
    draw_begin;
    /// Once a frame for each window that can be drawn on.
    draw;
    /// Once a frame, after the last `draw` system: the GPU module submits the frame.
    draw_end;
    /// Once a frame, last.
    frame_end;
    /// Once: undoes `start`.
    stop;
    /// Once: undoes `asset_open`.
    asset_close;
    /// Once: undoes `device_open`.
    device_close;
};

const PHASES := meta.values(Phase);

pub const Phase.is_opening := fn(phase: Phase) -> b8 {
    return phase.closing() is .some(_);
};

/// The phase that undoes this one.
pub const Phase.closing := fn(phase: Phase) -> ?Phase {
    return switch phase {
        case .device_open: { .some(.device_close) };
        case .asset_open: { .some(.asset_close) };
        case .start: { .some(.stop) };
        case _: { .none };
    };
};

/// The phase that this one undoes.
pub const Phase.opening := fn(phase: Phase) -> ?Phase {
    return switch phase {
        case .device_close: { .some(.device_open) };
        case .asset_close: { .some(.asset_open) };
        case .stop: { .some(.start) };
        case _: { .none };
    };
};

/// Which clock counts a tick.
pub const Clock := enum u8 {
    /// Stops with the game: skipped while it is paused, twice at double speed.
    game;
    /// Every tick: menus, tools and the interface.
    program;
};

/// What a run has that a system may need.
pub const Facility := enum u8 {
    /// At least one is open.
    window;
    gpu;
    sound;
    terminal;
    /// The program answers a network port.
    listener;
};
pub const Facilities := flags.flags(Facility);

/// Tags a function as a system. By phase it takes, in this order and leaving out any:
///
/// - `device_open`, `asset_open`, `start`: nothing, and returns `void` or a `Result(void, E)`.
/// - `stop`, `asset_close`, `device_close`: nothing.
/// - `tick`: `tick: app.Tick`.
/// - `draw`: `view: *mut window.Window`, `frame: app.Frame`.
/// - the rest: `frame: app.Frame`.
///
/// Systems of one phase run in the order `after` and `before` give, and in the order of their names where neither says.
/// A name that is no system, a cycle and a wrong signature are compile errors.
pub const System := struct {
    #tag.Key
    phase: Phase;
    /// Systems of the same phase by name, `physics.step`, or a whole group by its own. The name's module may be written
    /// with the directories in front of it, `engine/physics.step`, where two modules share one.
    after: Slice(*String) = .{};
    before: Slice(*String) = .{};
    /// What `group_set` turns on and off together: a menu, a level, a debug view.
    group: String = "";
    clock: Clock = .game;
    /// Skipped while one of them is missing, and `systems` says which. An opening phase fails for it, unless the system
    /// `is_optional` or the run is headless.
    needs: Facilities = .{};
    /// There once it has run, for an opening phase, until the module closes.
    provides: Facilities = .{};
    /// The program starts without it when it fails, and the log says why.
    is_optional: b8 = false;
    is_enabled: b8 = true;
    /// Draws only the window of this name, `window.Options.name`.
    window: String = "";
};

const SYSTEMS := meta.tagged(System);

/// What the compiler runs over each tag.
pub const System.check := fn(system: *System, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let .function(function) := target else {
        return refused(target.span, "a system is a function");
    };
    let allowed := parameters_of(system.phase);
    let mut position: u64 = 0;
    for parameter in meta.parameters(function) {
        while position < allowed.count and allowed[position] != parameter.type {
            position += 1;
        }
        if position == allowed.count {
            return refused(parameter.span, f"a system of the phase {system.phase} takes no {parameter.type} here");
        }
        position += 1;
    }
    let result := meta.result(function);
    if result != void and not (system.phase.is_opening() and meta.generic(result) == Result) {
        return refused(target.span, "a system returns nothing, or a `Result(void, E)` in a phase that opens");
    }
    if system.window.count > 0 and system.phase != .draw {
        return refused(target.span, "only a system of the phase draw has a window");
    }
    if not system.provides.is_empty() and not system.phase.is_opening() {
        return refused(target.span, "only a system of a phase that opens provides something");
    }
    return order_check(system, target);
};

const parameters_of := fn(phase: Phase) -> Slice(*type) {
    return switch phase {
        case .device_open, .asset_open, .start, .stop, .asset_close, .device_close: { .{} };
        case .tick: { .{ app.Tick } };
        case .draw: { .{ *mut window.Window, app.Frame } };
        case .frame, .draw_begin, .draw_end, .frame_end: { .{ app.Frame } };
    };
};

const order_check := fn(system: *System, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let memory := meta.arena();
    let mut links := Link[].create(memory);
    let mut own: u64 = 0;
    for entry in SYSTEMS {
        if entry.tag.phase == system.phase {
            if entry.target.symbol == target.symbol {
                own = links.items.count;
            }
            if links.push(.{ name = stem(entry.target.symbol), tag = entry.tag }) is .error(_) {
                return refused(target.span, "the systems of its phase do not fit the compiler's memory");
            }
        }
    }
    for wanted in system.after {
        if not is_known(links.items, wanted) {
            return refused(
                target.span,
                f"`after` names {wanted}, which is no system or group of the phase {system.phase}",
            );
        }
    }
    for wanted in system.before {
        if not is_known(links.items, wanted) {
            return refused(
                target.span,
                f"`before` names {wanted}, which is no system or group of the phase {system.phase}",
            );
        }
    }
    // The phase is put in order once, by its first system, which reports a cycle at the system that starts it.
    if own > 0 {
        return .{};
    }
    if let .error(.cycle(circle)) := ordered(links.items, memory) {
        let mut seen: u64 = 0;
        for entry in SYSTEMS {
            if entry.tag.phase == system.phase {
                if seen == circle.first {
                    return refused(entry.target.span, f"these systems wait for each other: {circle.way}");
                }
                seen += 1;
            }
        }
    }
    return .{};
};

/// One error at `span`, which each check of a tag of this engine answers with.
pub const refused := meta.refused;

// The order.

const Link := struct { name: String; tag: System; };

const OrderError := union {
    cycle: struct { first: u64; way: String; };
    out_of_memory;
};

/// `engine/physics.step` of `engine/physics.step(app.Tick) -> void`.
const stem := fn(symbol: String) -> String {
    return if let .some((name, _)) := text.cut(symbol, '(') { name } else { symbol };
};

const is_named := fn(link: *Link, wanted: String) -> b8 {
    if link.name == wanted or (link.tag.group.count > 0 and link.tag.group == wanted) {
        return true;
    }
    let .some(front) := text.strip_suffix(link.name, wanted) else {
        return false;
    };
    return text.ends_with(front, "/");
};

const is_known := fn(links: Slice(*Link), wanted: String) -> b8 {
    for link in links {
        if is_named(link, wanted) {
            return true;
        }
    }
    return false;
};

const precedes := fn(first: *Link, second: *Link) -> b8 {
    for wanted in second.tag.after {
        if is_named(first, wanted) {
            return true;
        }
    }
    for wanted in first.tag.before {
        if is_named(second, wanted) {
            return true;
        }
    }
    return false;
};

/// The positions of `links` in the order they run: always the first, by its place in `links`, that waits for none.
///
/// 1. `edges_set` asks `precedes` once for each pair, and counts for each link how many have to run before it.
/// 2. Each round places the first link with none left to wait for, then takes it off the count of those it precedes.
const ordered := fn(links: Slice(*Link), memory: *mut arena.Arena) -> Result(Slice(*u64), OrderError) {
    let order := memory.push_uninitialized(u64, links.count)!;
    let is_placed := memory.push_uninitialized(b8, links.count)!;
    for placed in is_placed {
        *placed = false;
    }
    let waiting := memory.push_uninitialized(u64, links.count)!;
    let edges := memory.push_uninitialized(b8, links.count * links.count)!;
    edges_set(links, edges, waiting);
    for position in 0 .. links.count {
        let .some(found) := link_first_free(is_placed, waiting) else {
            return .error(cycle_of(links, is_placed, memory)!);
        };
        order[position] = found;
        is_placed[found] = true;
        for second in 0 .. links.count {
            if edges[found * links.count + second] {
                waiting[second] -= 1;
            }
        }
    }
    return order;
};

/// `edges[first * links.count + second]` says `first` has to run before `second`; `waiting[second]` counts those.
const edges_set := fn(links: Slice(*Link), edges: Slice(*mut b8), waiting: Slice(*mut u64)) {
    for second in 0 .. links.count {
        waiting[second] = 0;
    }
    for first in 0 .. links.count {
        for second in 0 .. links.count {
            let is_edge := first != second and precedes(&links[first], &links[second]);
            edges[first * links.count + second] = is_edge;
            if is_edge {
                waiting[second] += 1;
            }
        }
    }
};

/// The first link not placed yet that none not placed has to run before.
const link_first_free := fn(is_placed: Slice(*b8), waiting: Slice(*u64)) -> ?u64 {
    for candidate in 0 .. waiting.count {
        if not is_placed[candidate] and waiting[candidate] == 0 {
            return .some(candidate);
        }
    }
    return .none;
};

/// One not placed yet that has to run before `waiting`.
const waits_for := fn(links: Slice(*Link), is_placed: Slice(*b8), waiting: u64) -> ?u64 {
    for other in 0 .. links.count {
        if other != waiting and not is_placed[other] and precedes(&links[other], &links[waiting]) {
            return .some(other);
        }
    }
    return .none;
};

/// Everything left waits for something left, so going from one to what it waits for comes round.
const cycle_of := fn(
    links: Slice(*Link),
    is_placed: Slice(*b8),
    memory: *mut arena.Arena,
) -> Result(OrderError, arena.OutOfMemory) {
    let mut at: u64 = 0;
    while is_placed[at] {
        at += 1;
    }
    // After as many steps as there are links, `at` is on the circle and no longer on the way to it.
    for _ in 0 .. links.count {
        at = waits_for(links, is_placed, at).or(at);
    }
    let start := at;
    let mut first := at;
    let mut way := text.Buffer.create(memory);
    way.write(links[at].name)!;
    loop limit iterations links.count {
        at = waits_for(links, is_placed, at).or(start);
        first = if at < first { at } else { first };
        way.write(f" waits for {links[at].name}")!;
        if at == start {
            break;
        }
    }
    return .cycle(.{ first, way = way.view() });
};

// The systems while the program runs.

/// What a system added while the program runs is handed: the parts its phase has.
pub const Moment := struct {
    phase: Phase;
    frame: app.Frame;
    tick: ?app.Tick = .none;
    view: ?*mut window.Window = .none;
};

pub const SystemFunction := fn(moment: *Moment);

pub const SystemState := union {
    ready;
    /// An opening phase has not come to it, or it is a system of a module that did not open.
    not_started;
    /// Skipped for the first need that is missing.
    needs: Facility;
    /// Its opening failed, and why.
    failed: String;
};

/// One system as it stands: a debug window's row.
pub const SystemRow := struct {
    /// Its module and function, `engine/physics.step`.
    name: String;
    tag: System;
    site: meta.Location;
    /// `engine`, `program`, or whose it is.
    owner: String;
    is_enabled: b8;
    is_replaced: b8 = false;
    state: SystemState = .ready;
    runs: u64 = 0;
    /// What the frame at hand has given it so far.
    this_frame: time.Duration = .{};
    last_frame: time.Duration = .{};
    /// The most a frame gave it.
    worst_frame: time.Duration = .{};
    /// For one that opens, what the start took.
    total: time.Duration = .{};
    /// Its place among the tagged ones, `.none` for one added while the program runs.
    tagged: ?u32 = .none;
    /// Its module, `engine/physics` of `engine/physics.step`, set where the rows are put in order.
    module: String = "";
    /// No row before it in its phase belongs to its module, set where the rows are put in order.
    is_first_of_module: b8 = false;
    /// What runs in place of the tagged function.
    function: ?SystemFunction = .none;
};

pub const SystemError := union {
    /// `SYSTEMS_MAX` stand, or `CHANGES_MAX` changes wait.
    full;
    name_taken;
    /// What `after`, `before` or the call names is no system.
    unknown_system: String;
    /// Another system runs before or after it by name.
    still_named: String;
    /// The systems that wait for each other.
    cycle: String;
    out_of_memory;
};

const Change := union {
    system: struct { name: String; is_enabled: b8; };
    group: struct { name: String; is_enabled: b8; };
    replace: struct { name: String; function: ?SystemFunction; };
    add: SystemRow;
    remove: String;
};

pub const Schedule := struct {
    /// In the order they run, phase by phase.
    rows: SystemRow[];
    /// The rows of each phase, `rows[starts[phase]..starts[phase + 1]]`.
    starts: u64[PHASES.count + 1] = .{};
    groups_off: String[];
    /// The place in `rows` of each name, for `row_find`. `.none` until `memory_set` gives it its arena.
    names: ?map.Map(String, u32) = .none;
    /// How many phases run inside one another.
    depth: u32 = 0;
    changes: list.Fixed(Change, CHANGES_MAX) = .{};
};

const held := fn() -> *mut Schedule {
    return &mut context.app.schedule;
};

/// Lists the tagged systems anew. A rerun of `main` keeps what was turned off and what was added.
pub const build := fn() -> Result(void, SystemError) {
    let schedule := held();
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut fresh := SystemRow[].create(memory);
    let mut index: u32 = 0;
    unroll for entry in SYSTEMS {
        let name := stem(entry.target.symbol);
        let kept := row_find(name);
        _ = fresh.push(
            .{
                name,
                tag = entry.tag,
                site = entry.target.location,
                owner = owner_of(entry.target.location.file),
                is_enabled = if let .some(row) := kept { row.is_enabled } else { entry.tag.is_enabled },
                state = if entry.tag.phase.is_opening() { .not_started } else { .ready },
                tagged = .some(index),
            },
        )!;
        index += 1;
    }
    for row in schedule.rows {
        if row.tagged is .none {
            _ = fresh.push(*row)!;
        }
    }
    if fresh.items.count > SYSTEMS_MAX {
        return .error(.full);
    }
    return rows_set(fresh.items);
};

/// Puts `fresh` in order and in place of the rows, or leaves them as they are.
const rows_set := fn(fresh: Slice(*SystemRow)) -> Result(void, SystemError) {
    let schedule := held();
    let memory := context.temporary;
    let mut sorted := SystemRow[].create(memory);
    let mut starts: u64[PHASES.count + 1] = .{};
    for phase in PHASES {
        let mut links := Link[].create(memory);
        let mut places := u64[].create(memory);
        for place in 0 .. fresh.count {
            if fresh[place].tag.phase == *phase {
                _ = links.push(.{ name = fresh[place].name, tag = fresh[place].tag })!;
                _ = places.push(place)!;
            }
        }
        let order := switch ordered(links.items, memory) {
            case .value(order): { order };
            case .error(.cycle(circle)): {
                log.error("systems wait for each other", .{ phase = *phase, way = circle.way });
                return .error(.cycle(arena.print(context.allocator, circle.way)!));
            };
            case .error(.out_of_memory): { return .error(.out_of_memory); };
        };
        let mut modules := map.Map(String, b8).create(memory);
        for position in order {
            let mut row := fresh[places.items[*position]];
            row.module = module_of(row.name);
            let seen := modules.ensure(row.module, false)!;
            row.is_first_of_module = seen.is_new;
            _ = sorted.push(row)!;
        }
        starts[index_of(*phase) + 1] = sorted.items.count;
    }
    schedule.rows.clear();
    schedule.rows.append(sorted.items)!;
    schedule.starts = starts;
    names_set()!;
};

/// Makes `names` say where each row stands, once the rows are in order. A name two rows have is found at the first.
const names_set := fn() -> Result(void, arena.OutOfMemory) {
    let schedule := held();
    let .some(names) := &mut schedule.names else {
        return;
    };
    names.clear();
    names.reserve(schedule.rows.items.count)!;
    for position in 0 .. schedule.rows.items.count {
        _ = names.ensure(schedule.rows.items[position].name, convert.exact(u32, position))!;
    }
};

const owner_of := fn(path: String) -> String {
    let .some((first, _)) := text.cut(path, '/') else {
        return "program";
    };
    return if first == "src" { "program" } else { first };
};

/// The row of `name`: found by the whole name in one lookup, and otherwise by `is_named`, which also takes the name
/// without the directories of its module.
const row_find := fn(name: String) -> ?*mut SystemRow {
    let schedule := held();
    if let .some(names) := &schedule.names and let .some(place) := names.get(name) {
        return .some(&mut schedule.rows.items[convert.exact(u64, place)]);
    }
    for row in &mut schedule.rows {
        if is_named(&.{ name = row.name, tag = .{ phase = row.tag.phase } }, name) {
            return .some(row);
        }
    }
    return .none;
};

/// Which call may touch what: a system that runs has the rows under it, so a change waits for the outermost phase.
const change := fn(wanted: Change) -> Result(void, SystemError) {
    let schedule := held();
    if schedule.depth == 0 {
        return change_apply(wanted);
    }
    if schedule.changes.push(wanted) is .error(_) {
        log.warn("a change to the systems is refused: too many wait", .{ changes_max = CHANGES_MAX });
        return .error(.full);
    }
};

const changes_apply := fn() {
    let schedule := held();
    if schedule.depth > 0 or schedule.changes.count == 0 {
        return;
    }
    for wanted in schedule.changes.view() {
        if let .error(refusal) := change_apply(*wanted) {
            log.warn("a change to the systems is refused", .{ refusal });
        }
    }
    schedule.changes.clear();
};

/// Lets the rows stand in `memory` from here on, what was added before the loop began among them.
pub const memory_set := fn(memory: *mut arena.Arena) -> Result(void, arena.OutOfMemory) {
    let schedule := held();
    let rows := schedule.rows.items;
    let groups_off := schedule.groups_off.items;
    schedule.rows = .create(memory);
    schedule.groups_off = .create(memory);
    schedule.names = .some(map.Map(String, u32).create(memory));
    schedule.rows.append(rows)!;
    schedule.groups_off.append(groups_off)!;
    names_set()!;
};

const change_apply := fn(wanted: Change) -> Result(void, SystemError) {
    let schedule := held();
    switch wanted {
        case .system(asked): {
            let row := row_find(asked.name).or_error(.unknown_system(asked.name))!;
            row.is_enabled = asked.is_enabled;
            log.debug("system set", .{ system = row.name, is_enabled = asked.is_enabled });
        };
        case .group(asked): {
            schedule.groups_off.retain(fn[asked](name) *name != asked.name);
            if not asked.is_enabled {
                _ = schedule.groups_off.push(asked.name)!;
            }
            log.debug("group set", .{ group = asked.name, is_enabled = asked.is_enabled });
        };
        case .replace(asked): {
            let row := row_find(asked.name).or_error(.unknown_system(asked.name))!;
            if asked.function is .none and row.tagged is .none {
                return .error(.unknown_system(asked.name));
            }
            row.function = asked.function;
            row.is_replaced = asked.function is .some(_);
            log.info("system replaced", .{ system = row.name, is_replaced = row.is_replaced });
        };
        case .add(new): { row_add(new)!; };
        case .remove(name): { row_remove(name)!; };
    }
};

const row_add := fn(new: SystemRow) -> Result(void, SystemError) {
    let schedule := held();
    // Asked again: two of one name may have waited for the same phase to end.
    if row_find(new.name) is .some(_) {
        return .error(.name_taken);
    }
    if schedule.rows.items.count >= SYSTEMS_MAX {
        return .error(.full);
    }
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut fresh := SystemRow[].create(memory);
    fresh.append(schedule.rows.items)!;
    _ = fresh.push(new)!;
    for wanted in new.tag.after {
        names_one(fresh.items, new.tag.phase, *wanted)!;
    }
    for wanted in new.tag.before {
        names_one(fresh.items, new.tag.phase, *wanted)!;
    }
    rows_set(fresh.items)!;
    log.info("system added", .{ system = new.name, phase = new.tag.phase }, new.site);
};

const names_one := fn(rows: Slice(*SystemRow), phase: Phase, wanted: String) -> Result(void, SystemError) {
    for row in rows {
        if row.tag.phase == phase and is_named(&.{ name = row.name, tag = row.tag }, wanted) {
            return;
        }
    }
    return .error(.unknown_system(wanted));
};

const row_remove := fn(name: String) -> Result(void, SystemError) {
    let schedule := held();
    let row := row_find(name).or_error(.unknown_system(name))!;
    if row.tagged is .some(_) {
        // It is in the source: turning it off is what a program can do.
        return .error(.unknown_system(name));
    }
    let gone: Link = .{ name = row.name, tag = row.tag };
    for other in schedule.rows {
        if other.name == gone.name or other.tag.phase != gone.tag.phase {
            continue;
        }
        for wanted in other.tag.after {
            if is_named(&gone, *wanted) {
                return .error(.still_named(other.name));
            }
        }
        for wanted in other.tag.before {
            if is_named(&gone, *wanted) {
                return .error(.still_named(other.name));
            }
        }
    }
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut fresh := SystemRow[].create(memory);
    for other in schedule.rows {
        if other.name != gone.name {
            _ = fresh.push(*other)!;
        }
    }
    rows_set(fresh.items)!;
    log.info("system removed", .{ system = name });
};

// Every change below, made while a phase runs, is there once the phase is over.

/// `name` as `after` writes it, `physics.step`.
pub const system_set := fn(name: String, is_enabled: b8) -> Result(void, SystemError) {
    let row := row_find(name).or_error(.unknown_system(name))!;
    return change(.system(.{ name = row.name, is_enabled }));
};

pub const system_is_enabled := fn(name: String) -> b8 {
    let .some(row) := row_find(name) else {
        return false;
    };
    return row.is_enabled and group_is_enabled(row.tag.group);
};

/// Every system and event handler of the group, those not there yet too. The name must outlive the group.
pub const group_set := fn(group: String, is_enabled: b8) -> Result(void, SystemError) {
    return change(.group(.{ name = group, is_enabled }));
};

pub const group_is_enabled := fn(group: String) -> b8 {
    if group.count == 0 {
        return true;
    }
    for off in held().groups_off {
        if *off == group {
            return false;
        }
    }
    return true;
};

/// Runs `function` in the place of the named system until `system_restore`.
pub const system_replace := fn(name: String, function: SystemFunction) -> Result(void, SystemError) {
    let row := row_find(name).or_error(.unknown_system(name))!;
    return change(.replace(.{ name = row.name, function = .some(function) }));
};

pub const system_restore := fn(name: String) -> Result(void, SystemError) {
    let row := row_find(name).or_error(.unknown_system(name))!;
    return change(.replace(.{ name = row.name, function = .none }));
};

/// A system no tag names, a plugin's. `name` and the texts of the tag stand until it is removed. One of an opening phase
/// that is over never runs.
pub const system_add := fn(
    name: String,
    system: System,
    function: SystemFunction,
    site: meta.Location = meta.caller(),
) -> Result(void, SystemError) {
    if row_find(name) is .some(_) {
        return .error(.name_taken);
    }
    let owner := if let .some((module, _)) := text.cut(name, '.') { module } else { name };
    return change(
        .add(.{ name, tag = system, site, owner, is_enabled = system.is_enabled, function = .some(function) }),
    );
};

/// Only one that was added: a tagged one is turned off.
pub const system_remove := fn(name: String) -> Result(void, SystemError) {
    let row := row_find(name).or_error(.unknown_system(name))!;
    return change(.remove(row.name));
};

/// In the order they run, phase by phase.
pub const systems := fn() -> Slice(*SystemRow) {
    return held().rows.items;
};

// Running them.

/// One phase over its systems. `view` is the window drawn, and `clock` leaves out the systems of the other clock.
pub const phase_run := fn(phase: Phase, view: ?*mut window.Window = .none, clock: ?Clock = .none) {
    let schedule := held();
    let is_closing := phase.opening() is .some(_);
    let mut moment := moment_now(phase, view);
    let (from, to) := range_of(phase);
    schedule.depth += 1;
    for step in 0 .. to - from {
        let position := if is_closing { to - 1 - step } else { from + step };
        let row := &mut schedule.rows.items[position];
        if clock is .some(_) and clock != .some(row.tag.clock) {
            continue;
        }
        if is_due(row, view) {
            if phase == .tick {
                moment.tick = app.tick_turn(row.tag.clock);
            }
            // Only an opening system fails, and `phase_open` runs those.
            _ = row_run(row, &moment);
        }
        // Until the last of a module closes, the others find what the module provides.
        if is_closing and row.is_first_of_module {
            context.app.facilities = context.app.facilities & ~provided_by(row, phase);
        }
    }
    schedule.depth -= 1;
    changes_apply();
};

pub const OpenError := union {
    failed: struct { system: String; cause: error.Error; };
    needs_missing: struct { system: String; facility: Facility; };
};

/// One opening phase, up to the first system that fails.
pub const phase_open := fn(phase: Phase, is_headless: b8) -> Result(void, OpenError)
requires phase.is_opening()
{
    let schedule := held();
    let moment := moment_now(phase, .none);
    let (from, to) := range_of(phase);
    schedule.depth += 1;
    defer {
        schedule.depth -= 1;
        changes_apply();
    }
    for position in from .. to {
        let row := &mut schedule.rows.items[position];
        if not is_due(row, .none) {
            if not row.tag.is_optional and not is_headless {
                if let .needs(missing) := row.state {
                    return .error(.needs_missing(.{ system = row.name, facility = missing }));
                }
            }
            continue;
        }
        switch row_run(row, &moment) {
            case .value: {
                context.app.facilities = context.app.facilities | row.tag.provides;
                log.debug("started", .{ system = row.name, took = row.total });
            };
            case .error(cause): {
                row.state = .failed(
                    arena.print(schedule.rows.allocator.or(context.allocator), f"{cause}").or(
                        "no memory for the reason",
                    ),
                );
                if not row.tag.is_optional {
                    log.error("the program cannot start", .{ system = row.name, cause }, row.site);
                    return .error(.failed(.{ system = row.name, cause }));
                }
                log.warn("started without a system", .{ system = row.name, cause }, row.site);
            };
        }
    }
};

const moment_now := fn(phase: Phase, view: ?*mut window.Window) -> Moment {
    return .{ phase, frame = app.frame(), tick = app.tick_now(), view };
};

const index_of := fn(phase: Phase) -> u64 {
    return convert.exact(u64, meta.enum_value(phase));
};

const range_of := fn(phase: Phase) -> (u64, u64) {
    let starts := &held().starts;
    let index := index_of(phase);
    return (starts[index], starts[index + 1]);
};

/// Sets the row's state on the way, so that what is skipped says why.
const is_due := fn(row: *mut SystemRow, view: ?*mut window.Window) -> b8 {
    if not row.is_enabled or not group_is_enabled(row.tag.group) {
        return false;
    }
    if let .some(drawn) := view and row.tag.window.count > 0 and drawn.name() != row.tag.window {
        return false;
    }
    for wanted in row.tag.needs {
        if not (wanted in app.facilities()) {
            if not (row.state is .needs(_)) {
                log.debug("a system waits for what it needs", .{ system = row.name, facility = wanted });
            }
            row.state = .needs(wanted);
            return false;
        }
    }
    if let .some(opening) := row.tag.phase.opening() and not has_opened(row, opening) {
        row.state = .not_started;
        return false;
    }
    return true;
};

const module_of := fn(name: String) -> String {
    return if let .some(dot) := text.find_last(name, ".") { name[0 .. dot] } else { name };
};

/// Whether the module of `row` got through `opening`: one with nothing there to open has, if the phase came at all.
const has_opened := fn(row: *SystemRow, opening: Phase) -> b8 {
    let .some(reached) := context.app.opened else {
        return false;
    };
    if index_of(reached) < index_of(opening) {
        return false;
    }
    let (from, to) := range_of(opening);
    let mut has_any := false;
    for other in held().rows.items[from .. to] {
        if other.module == row.module {
            if other.state is .ready {
                return true;
            }
            has_any = true;
        }
    }
    return not has_any;
};

/// What the systems of the module that got through their opening provide.
const provided_by := fn(row: *SystemRow, closing: Phase) -> Facilities {
    let mut provided: Facilities = .{};
    if let .some(opening) := closing.opening() {
        let (from, to) := range_of(opening);
        for other in held().rows.items[from .. to] {
            if other.module == row.module and other.state is .ready {
                provided = provided | other.tag.provides;
            }
        }
    }
    return provided;
};

const row_run := fn(row: *mut SystemRow, moment: *Moment) -> Result(void, error.Error) {
    row.state = .ready;
    row.runs += 1;
    let started := if live.IS_MEASURING { context.clock.monotonic() } else { time.Duration.{} };
    defer {
        if live.IS_MEASURING {
            let took := context.clock.monotonic() - started;
            row.this_frame = row.this_frame + took;
            row.total = row.total + took;
        }
    }
    if let .some(function) := row.function {
        function(moment);
    } else if let .some(index) := row.tagged {
        tagged_call(index, moment)!;
    }
};

/// A direct call for each system, so the optimizer sees through it and a hot reload patches it.
const tagged_call := fn(wanted: u32, moment: *Moment) -> Result(void, error.Error) {
    let mut index: u32 = 0;
    unroll for entry in SYSTEMS {
        if index == wanted {
            return target_call(entry.target, moment);
        }
        index += 1;
    }
};

const target_call := fn($target: meta.Declaration, moment: *Moment) -> Result(void, error.Error) {
    if meta.result(target) != void {
        target()!;
    } else if meta.parameters(target).count == 0 {
        target();
    } else if meta.parameters(target)[0].type == app.Tick {
        let .some(tick) := moment.tick else {
            return;
        };
        target(tick);
    } else if meta.parameters(target)[0].type == app.Frame {
        target(moment.frame);
    } else {
        let .some(view) := moment.view else {
            return;
        };
        if meta.parameters(target).count == 1 {
            target(view);
        } else {
            target(view, moment.frame);
        }
    }
};

/// Closes the frame's account. `app.frame_end` calls it.
pub const times_roll := fn() {
    for row in &mut held().rows {
        row.last_frame = row.this_frame;
        if row.last_frame > row.worst_frame {
            row.worst_frame = row.last_frame;
        }
        row.this_frame = .{};
    }
};

// Reading them.

pub const Owner := struct {
    name: String;
    systems: u32 = 0;
    enabled: u32 = 0;
    last_frame: time.Duration = .{};
    total: time.Duration = .{};
};

/// The systems summed by whose they are, the costliest first.
pub const owners := fn(memory: *mut arena.Arena) -> Result(Slice(*Owner), arena.OutOfMemory) {
    let mut found := Owner[].create(memory);
    for row in systems() {
        let mut place := found.items.count;
        for index in 0 .. found.items.count {
            if found.items[index].name == row.owner {
                place = index;
            }
        }
        if place == found.items.count {
            _ = found.push(.{ name = row.owner })!;
        }
        let owner := &mut found.items[place];
        owner.systems += 1;
        if row.is_enabled and group_is_enabled(row.tag.group) {
            owner.enabled += 1;
        }
        owner.last_frame = owner.last_frame + row.last_frame;
        owner.total = owner.total + row.total;
    }
    slice.sort_by(found.items, fn(left, right) left.total > right.total, .some(arena.scratch(memory)));
    return found.items;
};

/// A line a phase, `tick: engine/physics.step, player.move (off)`, in the order they run.
pub const schedule_print := fn() {
    for phase in PHASES {
        let (from, to) := range_of(*phase);
        if from == to {
            continue;
        }
        io.print(f"{*phase}:");
        let mut separator := " ";
        for row in systems()[from .. to] {
            io.print(f"{separator}{row.name}");
            if not row.is_enabled or not group_is_enabled(row.tag.group) {
                io.print(" (off)");
            } else if let .needs(missing) := row.state {
                io.print(f" (needs {missing})");
            } else if row.state is .failed(_) {
                io.print(" (failed)");
            } else if row.is_replaced {
                io.print(" (replaced)");
            }
            separator = ", ";
        }
        io.println("");
    }
};
