//! The program generator through its public entry: one program per seed and per choice sequence, every program lexing
//! cleanly from its scope line, the options' bounds, any choice sequence, the simulated platform and the trace.

use std::path::PathBuf;
use std::sync::Arc;

use frontend::diagnostic::FileId;
use frontend::syntax::{TokenIndex, TokenKind, lex, scope_line_missing};
use fuzz::generate::{
    FunctionKind, GenerateOptions, LET_MUTABLE, LET_STATED, Malformed, NONE, NameIndex, Node, NodeKind, Program,
    TypeIndex, TypeKind, choices_from_bytes, node_value, operator_symbol, program_generate, program_print,
    program_replay,
};
use fuzz::reduce::{ReduceOptions, choices_shrink};
use harness::jobs::{SimulatedExecutor, map};
use harness::log::Level;
use harness::sim::{Faults, FileSystem, Platform, Random, Seed, SeededTest, failed_reads_assert, seeded_run};
use harness::trace::{EventKind, SessionOptions, session_begin};

const OPTIONS: GenerateOptions = GenerateOptions::STANDARD;
const NOTHING: GenerateOptions = GenerateOptions {
    aggregates_max: 0,
    members_max: 0,
    constants_max: 0,
    functions_max: 0,
    parameters_max: 0,
    statements_max: 0,
    block_depth_max: 0,
    expression_depth_max: 0,
    cases_max: 0,
};
const SINGLE: GenerateOptions = GenerateOptions {
    aggregates_max: 1,
    members_max: 1,
    constants_max: 1,
    functions_max: 1,
    parameters_max: 1,
    statements_max: 1,
    block_depth_max: 1,
    expression_depth_max: 1,
    cases_max: 1,
};
const WIDE: GenerateOptions = GenerateOptions {
    aggregates_max: 8,
    members_max: 6,
    constants_max: 6,
    functions_max: 8,
    parameters_max: 5,
    statements_max: 6,
    block_depth_max: 4,
    expression_depth_max: 4,
    cases_max: 6,
};
const OPTION_SETS: [GenerateOptions; 4] = [OPTIONS, NOTHING, SINGLE, WIDE];
const SEQUENCE_LENGTH_MAX: u64 = 4096;
const SIMULATED_PROGRAMS: u64 = 16;
/// The largest `limit iterations` a generated loop states.
const LOOP_LIMIT_MAX: u64 = 16;

fn node_at(program: &Program, node: u32) -> Node {
    program.node(node).expect("a generated node id names a node")
}

fn list_items(program: &Program, list: u32) -> &[u32] {
    program.list(list).expect("a generated list id names a list")
}

fn scope_name(program: &Program) -> &str {
    program.scope_name_text().expect("a generated scope name is UTF-8")
}

/// A program's size in the terms of `GenerateOptions`, each field the largest of its kind, read off the tree.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Measure {
    aggregates: u32,
    /// Members of one struct or union.
    members: u32,
    constants: u32,
    /// Functions beside `main` and the `@c_import`.
    functions: u32,
    /// Parameters of one of those functions.
    parameters: u32,
    /// Statements one block drew, a loop's guard, a function's closing `return` and a value body's value aside.
    statements: u32,
    block_depth: u32,
    expression_depth: u32,
    /// Integer cases of one `switch`.
    cases: u32,
}

/// What a body holds beside the statements it drew.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyShape {
    Plain,
    /// The closing `return` last.
    Function,
    /// The guard first, whose arms are the loop's, not drawn.
    Loop,
    /// The value last.
    Value,
}

fn measure(program: &Program) -> Measure {
    let plain = || program.functions.iter().filter(|function| function.kind == FunctionKind::Plain);
    let mut measure = Measure {
        aggregates: program.aggregates.len() as u32,
        members: program.aggregates.iter().map(|aggregate| aggregate.members_count).max().unwrap_or(0),
        constants: program.constants.len() as u32,
        functions: plain().count() as u32,
        parameters: plain().map(|function| function.parameters_count).max().unwrap_or(0),
        ..Measure::default()
    };
    for function in &program.functions {
        if function.kind != FunctionKind::CImport {
            let shape = if function.return_type == TypeIndex::NONE { BodyShape::Plain } else { BodyShape::Function };
            body_measure(program, function.body, 0, shape, &mut measure);
        }
    }
    measure
}

fn body_measure(program: &Program, list: u32, block_depth: u32, shape: BodyShape, measure: &mut Measure) {
    let items = list_items(program, list);
    let beside = u32::from(shape != BodyShape::Plain);
    measure.statements = measure.statements.max((items.len() as u32).saturating_sub(beside));
    measure.block_depth = measure.block_depth.max(block_depth);
    for (position, &item) in items.iter().enumerate() {
        match shape {
            BodyShape::Loop if position == 0 => {
                expression_root(program, node_at(program, item).first, block_depth, measure)
            }
            BodyShape::Value if position + 1 == items.len() => expression_root(program, item, block_depth, measure),
            _ => statement_measure(program, item, block_depth, measure),
        }
    }
}

fn expression_root(program: &Program, node: u32, block_depth: u32, measure: &mut Measure) {
    if node != NONE {
        let depth = expression_measure(program, node, block_depth, measure);
        measure.expression_depth = measure.expression_depth.max(depth);
    }
}

fn statement_measure(program: &Program, node: u32, block_depth: u32, measure: &mut Measure) {
    let entry = node_at(program, node);
    match entry.kind {
        NodeKind::Let | NodeKind::Break => expression_root(program, entry.second, block_depth, measure),
        NodeKind::Assign => {
            expression_root(program, entry.first, block_depth, measure);
            expression_root(program, entry.second, block_depth, measure);
        }
        NodeKind::Evaluate | NodeKind::Return => expression_root(program, entry.first, block_depth, measure),
        NodeKind::Switch => {
            expression_root(program, entry.first, block_depth, measure);
            arms_measure(program, entry.second, block_depth, BodyShape::Plain, measure);
        }
        NodeKind::Loop => {
            expression_root(program, program.extra[entry.first as usize + 1], block_depth, measure);
            body_measure(program, entry.second, block_depth + 1, BodyShape::Loop, measure);
        }
        NodeKind::Block => body_measure(program, entry.second, block_depth + 1, BodyShape::Plain, measure),
        _ => {}
    }
}

fn arms_measure(program: &Program, arms: u32, block_depth: u32, shape: BodyShape, measure: &mut Measure) {
    let cases =
        list_items(program, arms).iter().filter(|&&arm| node_at(program, arm).kind == NodeKind::CaseInteger).count();
    measure.cases = measure.cases.max(cases as u32);
    for &arm in list_items(program, arms) {
        body_measure(program, node_at(program, arm).second, block_depth + 1, shape, measure);
    }
}

/// The nesting of operators, calls, conversions and `meta.element` under `node`; a value `switch` or block counts
/// its scrutinee and body as statements of their own.
fn expression_measure(program: &Program, node: u32, block_depth: u32, measure: &mut Measure) -> u32 {
    let entry = node_at(program, node);
    let mut nested = |operand: u32| expression_measure(program, operand, block_depth, measure);
    if operator_symbol(entry.kind).is_some() {
        return 1 + nested(entry.first).max(nested(entry.second));
    }
    match entry.kind {
        NodeKind::Call => {
            1 + list_items(program, entry.second).iter().map(|&argument| nested(argument)).max().unwrap_or(0)
        }
        NodeKind::Convert => 1 + nested(entry.first),
        NodeKind::Element => 1 + nested(entry.first).max(nested(entry.second)),
        NodeKind::Field
        | NodeKind::Dereference
        | NodeKind::PointerRead
        | NodeKind::Address
        | NodeKind::AddressMutable => nested(entry.first),
        NodeKind::SwitchValue => {
            expression_root(program, entry.first, block_depth, measure);
            arms_measure(program, entry.second, block_depth, BodyShape::Value, measure);
            0
        }
        NodeKind::BlockValue => {
            body_measure(program, entry.second, block_depth + 1, BodyShape::Value, measure);
            0
        }
        _ => 0,
    }
}

/// The program lexes with no error token, its tokens give its source back, and its first line is `scope <name>;`
/// with the name the program reports, so `check` finds no N0001 for a file named after it.
fn lexes_from_scope_line(program: &Program) -> Result<(), String> {
    let tokens = lex(&program.source);
    if let Some(index) = tokens.kinds.iter().position(|kind| kind.is_error()) {
        let text = String::from_utf8_lossy(tokens.text(TokenIndex(index as u32), &program.source)).into_owned();
        return Err(format!("error token {:?} {text:?}", tokens.kinds[index]));
    }
    let joined: Vec<u8> = tokens.items(&program.source).flat_map(|item| item.text.to_vec()).collect();
    if joined != program.source {
        return Err("the tokens do not give the source back".to_owned());
    }
    let name = scope_name(program);
    if !program.source.starts_with(format!("scope {name};\n").as_bytes()) {
        return Err(format!("the source does not begin with `scope {name};`"));
    }
    let first = tokens.significant(TokenIndex(0));
    let second = tokens.significant(TokenIndex(first.0 + 1));
    if tokens.kind(first) != TokenKind::Scope || tokens.text(second, &program.source) != name.as_bytes() {
        return Err("the first tokens are not `scope` and the scope's name".to_owned());
    }
    match scope_line_missing(&tokens, &program.source, FileId(0), name) {
        Some(diagnostic) => Err(format!("N0001 on a generated program: {diagnostic:?}")),
        None => Ok(()),
    }
}

fn within(measure: &Measure, options: &GenerateOptions) -> Result<(), String> {
    let bounds = [
        ("aggregates", measure.aggregates, options.aggregates_max),
        ("members", measure.members, options.members_max),
        ("constants", measure.constants, options.constants_max),
        ("functions", measure.functions, options.functions_max),
        ("parameters", measure.parameters, options.parameters_max),
        ("statements", measure.statements, options.statements_max),
        ("block depth", measure.block_depth, options.block_depth_max),
        ("expression depth", measure.expression_depth, options.expression_depth_max),
        ("cases", measure.cases, options.cases_max),
    ];
    match bounds.iter().find(|(_, found, bound)| found > bound) {
        Some((what, found, bound)) => Err(format!("{what} {found} past its bound {bound}")),
        None => Ok(()),
    }
}

/// The program its own choices replay, byte for byte and choice for choice.
fn replays_itself(program: &Program, options: &GenerateOptions) -> Result<(), String> {
    let replayed = program_replay(&program.choices, options);
    if replayed.source != program.source {
        return Err("its choices replay another source".to_owned());
    }
    if replayed.choices != program.choices {
        return Err("its choices replay other choices".to_owned());
    }
    Ok(())
}

#[test]
fn generate_same_seed_gives_identical_program() {
    let test = SeededTest { target: "fuzz", name: "generate_same_seed_gives_identical_program", seeds_full: 1000 };
    seeded_run(&test, |seed| {
        let first = program_generate(seed, &OPTIONS);
        let second = program_generate(seed, &OPTIONS);
        if first.source != second.source || first.choices != second.choices {
            return Err("two generations of one seed differ".to_owned());
        }
        Ok(())
    });
}

#[test]
fn generate_seeds_give_different_programs() {
    let sources: Vec<Vec<u8>> = (0..64).map(|seed| program_generate(Seed(seed), &OPTIONS).source).collect();
    let mut distinct = sources.clone();
    distinct.sort();
    distinct.dedup();
    assert!(distinct.len() > 60, "64 seeds give only {} programs", distinct.len());
}

#[test]
fn generate_choices_replay_the_program() {
    let test = SeededTest { target: "fuzz", name: "generate_choices_replay_the_program", seeds_full: 1000 };
    seeded_run(&test, |seed| replays_itself(&program_generate(seed, &OPTIONS), &OPTIONS));
}

#[test]
fn generate_lexes_without_error_tokens() {
    let test = SeededTest { target: "fuzz", name: "generate_lexes_without_error_tokens", seeds_full: 10_000 };
    seeded_run(&test, |seed| lexes_from_scope_line(&program_generate(seed, &OPTIONS)));
}

#[test]
fn generate_programs_begin_with_scope_line() {
    let test = SeededTest { target: "fuzz", name: "generate_programs_begin_with_scope_line", seeds_full: 10_000 };
    seeded_run(&test, |seed| {
        let program = program_generate(seed, &OPTIONS);
        let line_end = program.source.iter().position(|&byte| byte == b'\n').unwrap_or(program.source.len());
        let line = String::from_utf8_lossy(&program.source[..line_end]).into_owned();
        let name = scope_name(&program);
        let identifier = name.bytes().next().is_some_and(|byte| byte.is_ascii_lowercase())
            && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
        if line != format!("scope {name};") || !identifier {
            return Err(format!("the first line is {line:?}"));
        }
        Ok(())
    });
}

#[test]
fn generate_stays_within_options() {
    let test = SeededTest { target: "fuzz", name: "generate_stays_within_options", seeds_full: 1000 };
    seeded_run(&test, |seed| {
        for options in &OPTION_SETS {
            let program = program_generate(seed, options);
            within(&measure(&program), options).map_err(|message| format!("{message} under {options:?}"))?;
            lexes_from_scope_line(&program)?;
        }
        Ok(())
    });
}

#[test]
fn generate_reaches_every_bound() {
    let mut largest = Measure::default();
    for seed in 0..2000 {
        let found = measure(&program_generate(Seed(seed), &OPTIONS));
        largest.aggregates = largest.aggregates.max(found.aggregates);
        largest.members = largest.members.max(found.members);
        largest.constants = largest.constants.max(found.constants);
        largest.functions = largest.functions.max(found.functions);
        largest.parameters = largest.parameters.max(found.parameters);
        largest.statements = largest.statements.max(found.statements);
        largest.block_depth = largest.block_depth.max(found.block_depth);
        largest.expression_depth = largest.expression_depth.max(found.expression_depth);
        largest.cases = largest.cases.max(found.cases);
    }
    let bounds = Measure {
        aggregates: OPTIONS.aggregates_max,
        members: OPTIONS.members_max,
        constants: OPTIONS.constants_max,
        functions: OPTIONS.functions_max,
        parameters: OPTIONS.parameters_max,
        statements: OPTIONS.statements_max,
        block_depth: OPTIONS.block_depth_max,
        expression_depth: OPTIONS.expression_depth_max,
        cases: OPTIONS.cases_max,
    };
    assert_eq!(largest, bounds, "2000 seeds leave a bound unreached");
}

#[test]
fn generate_nothing_options_give_scope_line_and_empty_main() {
    const LINES: [&str; 5] = [
        "",
        "const main := fn() {};",
        "pub const main := fn() {};",
        "const meta := scope \"std/meta\";",
        "@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;",
    ];
    for seed in 0..64 {
        let program = program_generate(Seed(seed), &NOTHING);
        let source = String::from_utf8(program.source.clone()).unwrap();
        let mut lines = source.lines();
        assert_eq!(lines.next(), Some(format!("scope {};", scope_name(&program)).as_str()));
        let rest: Vec<&str> = lines.collect();
        assert!(rest.iter().all(|line| LINES.contains(line)), "seed {seed} holds more than main: {source}");
        assert_eq!(rest.iter().filter(|line| line.contains("main")).count(), 1, "seed {seed} has one main");
        assert!(program.nodes.is_empty(), "no statement and no expression under all-zero bounds");
    }
}

#[test]
fn generate_any_choice_sequence_gives_a_program() {
    let test = SeededTest { target: "fuzz", name: "generate_any_choice_sequence_gives_a_program", seeds_full: 1000 };
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(SEQUENCE_LENGTH_MAX + 1) as usize;
        let sequence: Vec<u32> = (0..length).map(|_| random.next_u64() as u32).collect();
        for options in &OPTION_SETS {
            let program = program_replay(&sequence, options);
            lexes_from_scope_line(&program)?;
            within(&measure(&program), options)?;
            replays_itself(&program, options)?;
            if program.choices.iter().zip(&sequence).any(|(made, given)| made > given) {
                return Err("a replayed choice grew past the value given".to_owned());
            }
        }
        Ok(())
    });
}

#[test]
fn generate_extreme_choice_sequences_give_programs() {
    let sequences: [Vec<u32>; 4] = [Vec::new(), vec![0; 64], vec![u32::MAX; 1 << 16], vec![1; 1 << 16]];
    for sequence in &sequences {
        for options in &OPTION_SETS {
            let program = program_replay(sequence, options);
            lexes_from_scope_line(&program).unwrap();
            within(&measure(&program), options).unwrap();
            replays_itself(&program, options).unwrap();
        }
    }
    let empty = program_replay(&[], &OPTIONS);
    assert!(empty.choices.iter().all(|&choice| choice == 0), "past the end every choice is 0");
    assert_eq!(empty.source, program_replay(&[0; 64], &OPTIONS).source, "zeros past the end change nothing");
}

#[test]
fn generate_choices_from_bytes_read_little_endian_words() {
    assert_eq!(choices_from_bytes(&[]), Vec::<u32>::new());
    assert_eq!(choices_from_bytes(&[1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]), vec![1, u32::MAX]);
    assert_eq!(choices_from_bytes(&[2, 1]), vec![0x0102]);
    let program = program_replay(&choices_from_bytes(b"any fuzz input at all"), &OPTIONS);
    lexes_from_scope_line(&program).unwrap();
}

/// A job's program source and what the file system gave back for it, or the error of the write or the read; the outer
/// error is the job's.
type Written = Result<(Vec<u8>, Result<Vec<u8>, String>), String>;

/// Every program a job generates on the simulated executor, written to the simulated file system and read back,
/// each write and each read a fault point.
fn programs_through_platform(platform: &Platform, schedule: Seed) -> Vec<Written> {
    let files: Arc<dyn FileSystem> = platform.files.clone();
    let work = Arc::new(move |seed: u64| {
        let program = program_generate(Seed(seed), &OPTIONS);
        let path = PathBuf::from(format!("/project/{seed}/{}.nl", scope_name(&program)));
        let written = files.write(&path, &program.source);
        let read = written.and_then(|()| files.read(&path)).map_err(|error| error.to_string());
        if let Ok(read) = &read
            && lex(read).kinds.iter().any(|kind| kind.is_error())
        {
            return Err(format!("seed {seed} read back lexes to an error token"));
        }
        Ok((program.source, read))
    });
    let session =
        session_begin(SessionOptions { clock: platform.clock.clone(), fault_probe: None, log_level: Level::Error });
    let executor = SimulatedExecutor::with_clock(schedule, platform.clock.clone());
    let outputs = map(&executor, (0..SIMULATED_PROGRAMS).collect(), work)
        .into_iter()
        .map(|result| result.map_err(|crash| crash.message).and_then(|output| output))
        .collect();
    session.end();
    outputs
}

#[test]
fn generate_schedules() {
    let reference: Vec<Vec<u8>> =
        (0..SIMULATED_PROGRAMS).map(|seed| program_generate(Seed(seed), &OPTIONS).source).collect();
    let test = SeededTest { target: "fuzz", name: "generate_schedules", seeds_full: 100 };
    let mut failed = 0;
    seeded_run(&test, |seed| {
        let clean = Platform::simulated(seed, Faults::NONE);
        for (index, output) in programs_through_platform(&clean, seed).into_iter().enumerate() {
            match output {
                Ok((_, Err(message))) => {
                    return Err(format!("program {index} failed to read without faults: {message}"));
                }
                Ok((source, Ok(read))) if source == reference[index] && read == source => {}
                Ok(_) => return Err(format!("program {index} differs under schedule {seed:?}")),
                Err(message) => return Err(format!("program {index} failed without faults: {message}")),
            }
        }
        let faulted = Platform::simulated(seed, Faults::STANDARD);
        for (index, output) in programs_through_platform(&faulted, seed).into_iter().enumerate() {
            let (source, read) =
                output.map_err(|message| format!("program {index} failed under faults, {seed:?}: {message}"))?;
            let Ok(read) = read else {
                failed += 1;
                continue;
            };
            if source != reference[index] || !source.starts_with(&read) {
                return Err(format!("program {index} under faults reads what was not written, {seed:?}"));
            }
        }
        Ok(())
    });
    failed_reads_assert(&test, failed);
}

#[test]
fn generate_records_probe_log_and_counters() {
    let session = session_begin(SessionOptions {
        clock: Platform::simulated(Seed(0), Faults::NONE).clock,
        fault_probe: None,
        log_level: Level::Trace,
    });
    let program = program_generate(Seed(3), &OPTIONS);
    let replayed = program_replay(&program.choices, &OPTIONS);
    let trace = session.end();
    let found = |kind: EventKind, name: &str| {
        trace.events.iter().filter(|event| event.kind == kind && trace.name(event) == name).count()
    };
    assert_eq!(found(EventKind::SpanBegin, "generate"), 2);
    assert_eq!(found(EventKind::Log, "generate.program"), 2);
    for counter in ["generate.nodes", "generate.choices", "generate.bytes"] {
        assert_eq!(found(EventKind::Counter, counter), 2, "counter {counter}");
    }
    let bytes =
        trace.events.iter().find(|event| event.kind == EventKind::Counter && trace.name(event) == "generate.bytes");
    assert_eq!(bytes.map(|event| event.arguments[0]), Some(replayed.source.len() as u64));
}

/// A rule of the language a generated tree must keep, past what the lexer sees, until the parser and checker judge it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rule {
    /// A `let` without a stated type infers the value's own type, R-210, which is the type its binding records; a value
    /// without one, an untyped literal or an operator folding untyped operands, R-261, R-115, states it.
    InferredLet,
    /// One operand of an operator has a type of its own, since the expected type never flows through an operator.
    OperandTyped,
    /// A pointer read stands only where its pointee is wanted, R-283: never as a scrutinee, a `:=` value, a
    /// conversion's operand, or an operator's operand beside one without a type of its own.
    PointerRead,
    /// `meta.element`'s index stays inside the one-element provenance every pointer here has, R-327, R-325.
    ElementIndex,
    /// A pointer stored into a place points at what outlives the place's root binding, R-327.
    Lifetime,
    /// A loop's `limit iterations` is an untyped literal or a `u64` constant, at most 16 so every loop ends soon,
    /// R-067.
    LoopLimit,
}

/// What an expression's place wants of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    /// A value of a type the place names, which a pointer read gives by reading.
    Typed,
    /// A value of its own type: a scrutinee, a `:=` value, a conversion's operand, a place's base.
    Own,
}

/// Walks every body, recording each binding's block depth by name and each rule an expression breaks.
struct Soundness<'program> {
    program: &'program Program,
    depths: Vec<u32>,
    broken: Vec<(Rule, u32)>,
}

impl Soundness<'_> {
    fn check(program: &Program) -> Vec<(Rule, u32)> {
        let mut soundness = Soundness { program, depths: vec![u32::MAX; program.names.ends.len()], broken: Vec::new() };
        for function in &program.functions {
            if function.kind == FunctionKind::CImport {
                continue;
            }
            for parameter in program.function_parameters(function).expect("a function's parameters exist") {
                soundness.depths[parameter.name.0 as usize] = 0;
            }
            soundness.body(function.body, 0);
        }
        soundness.broken
    }

    fn body(&mut self, list: u32, depth: u32) {
        for &item in list_items(self.program, list) {
            match node_at(self.program, item).kind {
                NodeKind::Let
                | NodeKind::Assign
                | NodeKind::Evaluate
                | NodeKind::Return
                | NodeKind::Break
                | NodeKind::Continue
                | NodeKind::Switch
                | NodeKind::Loop
                | NodeKind::Block => self.statement(item, depth),
                _ => self.expression(item, depth, Wanted::Typed),
            }
        }
    }

    fn arms(&mut self, arms: u32, depth: u32) {
        for &arm in list_items(self.program, arms) {
            let entry = node_at(self.program, arm);
            if entry.kind == NodeKind::CaseVariant {
                let binding = self.program.extra[entry.first as usize + 1];
                if binding != NONE {
                    self.depths[binding as usize] = depth + 1;
                }
            }
            self.body(entry.second, depth + 1);
        }
    }

    fn statement(&mut self, node: u32, depth: u32) {
        let entry = node_at(self.program, node);
        match entry.kind {
            NodeKind::Let => {
                let stated = entry.mark & LET_STATED != 0;
                if !stated && self.inferred(entry.second) != Some(entry.type_index) {
                    self.broken.push((Rule::InferredLet, node));
                }
                self.expression(entry.second, depth, if stated { Wanted::Typed } else { Wanted::Own });
                self.depths[entry.first as usize] = depth;
            }
            NodeKind::Assign => {
                self.expression(entry.first, depth, Wanted::Own);
                self.expression(entry.second, depth, Wanted::Typed);
                let place = node_at(self.program, entry.first);
                let pointer = matches!(
                    self.program.type_entry(place.type_index).map(|found| found.kind),
                    Some(TypeKind::Pointer | TypeKind::PointerMutable)
                );
                if place.kind == NodeKind::Binding && pointer {
                    let place_depth = self.depths[place.first as usize];
                    if self.target_depth(entry.second).is_some_and(|target| target > place_depth) {
                        self.broken.push((Rule::Lifetime, node));
                    }
                }
            }
            NodeKind::Evaluate | NodeKind::Return if entry.first != NONE => {
                self.expression(entry.first, depth, Wanted::Typed)
            }
            NodeKind::Break if entry.second != NONE => self.expression(entry.second, depth, Wanted::Typed),
            NodeKind::Switch => {
                self.expression(entry.first, depth, Wanted::Own);
                self.arms(entry.second, depth);
            }
            NodeKind::Loop => {
                let limit = self.program.extra[entry.first as usize + 1];
                let bound = node_at(self.program, limit);
                let value = match bound.kind {
                    NodeKind::Integer => Some(node_value(bound)),
                    NodeKind::Constant => {
                        self.program.constants.get(bound.first as usize).map(|constant| constant.value)
                    }
                    _ => None,
                };
                if bound.type_index != TypeIndex::U64 || !value.is_some_and(|value| value <= LOOP_LIMIT_MAX) {
                    self.broken.push((Rule::LoopLimit, node));
                }
                self.expression(limit, depth, Wanted::Typed);
                self.body(entry.second, depth + 1);
            }
            NodeKind::Block => self.body(entry.second, depth + 1),
            _ => {}
        }
    }

    fn expression(&mut self, node: u32, depth: u32, wanted: Wanted) {
        let entry = node_at(self.program, node);
        if operator_symbol(entry.kind).is_some() {
            let (left, right) = (node_at(self.program, entry.first), node_at(self.program, entry.second));
            let read = |operand: Node| operand.kind == NodeKind::PointerRead;
            let (left_borrowed, right_borrowed) =
                (read(left) || self.untyped(entry.first), read(right) || self.untyped(entry.second));
            if (read(left) && right_borrowed) || (read(right) && left_borrowed) {
                self.broken.push((Rule::PointerRead, node));
            }
            if left_borrowed && right_borrowed {
                self.broken.push((Rule::OperandTyped, node));
            }
            self.expression(entry.first, depth, Wanted::Typed);
            self.expression(entry.second, depth, Wanted::Typed);
            return;
        }
        match entry.kind {
            NodeKind::PointerRead if wanted == Wanted::Own => self.broken.push((Rule::PointerRead, node)),
            NodeKind::Call => {
                for &argument in list_items(self.program, entry.second) {
                    self.expression(argument, depth, Wanted::Typed);
                }
            }
            NodeKind::Field
            | NodeKind::Dereference
            | NodeKind::Address
            | NodeKind::AddressMutable
            | NodeKind::Convert => self.expression(entry.first, depth, Wanted::Own),
            NodeKind::Element => {
                self.expression(entry.first, depth, Wanted::Own);
                let index = node_at(self.program, entry.second);
                if index.kind != NodeKind::Integer || node_value(index) != 0 {
                    self.broken.push((Rule::ElementIndex, node));
                }
            }
            NodeKind::SwitchValue => {
                self.expression(entry.first, depth, Wanted::Own);
                self.arms(entry.second, depth);
            }
            NodeKind::BlockValue => self.body(entry.second, depth + 1),
            _ => {}
        }
    }

    /// Whether a value has no type of its own: an untyped integer or boolean literal, R-261, R-115, or an operator
    /// folding untyped operands, which stays untyped.
    fn untyped(&self, node: u32) -> bool {
        let entry = node_at(self.program, node);
        match entry.kind {
            NodeKind::Integer | NodeKind::Boolean => true,
            kind if operator_symbol(kind).is_some() => self.untyped(entry.first) && self.untyped(entry.second),
            _ => false,
        }
    }

    /// The type `:=` infers from a value: none for an untyped one or a value `switch` or block, whose arms give it,
    /// and the pointer's own for a pointer read.
    fn inferred(&self, node: u32) -> Option<TypeIndex> {
        if self.untyped(node) {
            return None;
        }
        let entry = node_at(self.program, node);
        match entry.kind {
            NodeKind::SwitchValue | NodeKind::BlockValue => None,
            NodeKind::PointerRead => Some(node_at(self.program, entry.first).type_index),
            _ => Some(entry.type_index),
        }
    }

    /// The block depth of the binding a pointer value's target lives no shorter than, none for a string constant.
    fn target_depth(&self, node: u32) -> Option<u32> {
        let entry = node_at(self.program, node);
        match entry.kind {
            NodeKind::Binding => Some(self.depths[entry.first as usize]),
            NodeKind::Element
            | NodeKind::Address
            | NodeKind::AddressMutable
            | NodeKind::Field
            | NodeKind::Dereference => self.target_depth(entry.first),
            _ => None,
        }
    }
}

fn rule_kept(rule: Rule, seed: Seed) -> Result<(), String> {
    let program = program_generate(seed, &OPTIONS);
    match Soundness::check(&program).iter().find(|(broken, _)| *broken == rule) {
        Some((_, node)) => Err(format!("node {node} breaks {rule:?} in\n{}", String::from_utf8_lossy(&program.source))),
        None => Ok(()),
    }
}

#[test]
fn generate_inferred_lets_have_their_bindings_type() {
    let test =
        SeededTest { target: "fuzz", name: "generate_inferred_lets_have_their_bindings_type", seeds_full: 10_000 };
    seeded_run(&test, |seed| rule_kept(Rule::InferredLet, seed));
}

#[test]
fn generate_pointer_reads_stand_where_pointee_wanted() {
    let test =
        SeededTest { target: "fuzz", name: "generate_pointer_reads_stand_where_pointee_wanted", seeds_full: 10_000 };
    seeded_run(&test, |seed| rule_kept(Rule::PointerRead, seed));
}

#[test]
fn generate_operators_have_an_operand_of_its_own_type() {
    let test =
        SeededTest { target: "fuzz", name: "generate_operators_have_an_operand_of_its_own_type", seeds_full: 10_000 };
    seeded_run(&test, |seed| rule_kept(Rule::OperandTyped, seed));
}

#[test]
fn generate_element_index_stays_in_provenance() {
    let test = SeededTest { target: "fuzz", name: "generate_element_index_stays_in_provenance", seeds_full: 10_000 };
    seeded_run(&test, |seed| rule_kept(Rule::ElementIndex, seed));
}

#[test]
fn generate_stored_pointers_outlive_their_place() {
    let test = SeededTest { target: "fuzz", name: "generate_stored_pointers_outlive_their_place", seeds_full: 10_000 };
    seeded_run(&test, |seed| rule_kept(Rule::Lifetime, seed));
}

#[test]
fn generate_loop_limits_are_small_literals_or_constants() {
    let test =
        SeededTest { target: "fuzz", name: "generate_loop_limits_are_small_literals_or_constants", seeds_full: 10_000 };
    seeded_run(&test, |seed| rule_kept(Rule::LoopLimit, seed));
}

/// The symbol tokens of `source`.
fn symbols_found(source: &[u8]) -> Vec<Vec<u8>> {
    let tokens = lex(source);
    tokens.items(source).filter(|item| item.kind == TokenKind::Symbol).map(|item| item.text.to_vec()).collect()
}

/// The shifts land at P5 with R-116's `$U: Unsigned` right operand, so no P1a program holds one.
#[test]
fn generate_writes_no_shift_before_p5() {
    for seed in 0..500 {
        let program = program_generate(Seed(seed), &OPTIONS);
        let shift = symbols_found(&program.source).into_iter().find(|text| text == b"<<" || text == b">>");
        assert_eq!(shift, None, "seed {seed} writes a shift:\n{}", String::from_utf8_lossy(&program.source));
    }
}

/// `&mut *pointer` and pointers to pointers, `*mut *T`, which the parser reads a prefix operator after `mut` for.
#[test]
fn generate_reborrows_and_points_at_pointers() {
    let programs: Vec<Program> = (0..2_000).map(|seed| program_generate(Seed(seed), &OPTIONS)).collect();
    let holds =
        |text: &str| programs.iter().any(|program| program.source.windows(text.len()).any(|at| at == text.as_bytes()));
    assert!(holds("&mut *"), "no program takes `&mut *pointer`");
    assert!(holds(": *mut *"), "no program states a pointer to a pointer");
    for program in &programs {
        let symbols = symbols_found(&program.source);
        let run = symbols.iter().find(|text| *text == b"**" || *text == b"&*" || *text == b"&&");
        assert_eq!(run, None, "one run names no operator, R-257:\n{}", String::from_utf8_lossy(&program.source));
    }
}

/// The rules one edit of a sound tree breaks, and the edit.
type Plant<'edit> = (&'edit [Rule], &'edit dyn Fn(&mut Program));

#[test]
fn generate_soundness_walk_finds_planted_breaks() {
    let program = (0..)
        .map(|seed| program_generate(Seed(seed), &OPTIONS))
        .find(|program| {
            let has = |kind: NodeKind| program.nodes.iter().any(|node| node.kind == kind);
            has(NodeKind::Let) && has(NodeKind::Element) && has(NodeKind::PointerRead) && has(NodeKind::Loop)
        })
        .expect("some seed generates a let, a `meta.element`, a pointer read and a loop");
    assert_eq!(Soundness::check(&program), []);
    let position = |kind: NodeKind| program.nodes.iter().position(|node| node.kind == kind).expect("present") as u32;
    let untyped = |type_index: TypeIndex, value: u32| Node {
        kind: NodeKind::Integer,
        mark: 0,
        type_index,
        first: value,
        second: 0,
    };
    let node_append = |planted: &mut Program, node: Node| {
        planted.nodes.push(node);
        planted.nodes.len() as u32 - 1
    };
    let boolean =
        |value: u32| Node { kind: NodeKind::Boolean, mark: 0, type_index: TypeIndex::B8, first: value, second: 0 };
    let equal =
        |first: u32, second: u32| Node { kind: NodeKind::Equal, mark: 0, type_index: TypeIndex::B8, first, second };
    let let_bind = |planted: &mut Program, mark: u8, value: u32| {
        let let_node = &mut planted.nodes[position(NodeKind::Let) as usize];
        (let_node.mark, let_node.type_index, let_node.second) = (mark, TypeIndex::B8, value);
    };
    let pointer = program.nodes[program.nodes[position(NodeKind::PointerRead) as usize].first as usize].type_index;
    let plants: [Plant; 7] = [
        (&[Rule::ElementIndex], &|planted| {
            let element = planted.nodes[position(NodeKind::Element) as usize];
            planted.nodes[element.second as usize].first = 1;
        }),
        (&[Rule::InferredLet, Rule::PointerRead], &|planted| {
            let let_node = position(NodeKind::Let) as usize;
            planted.nodes[let_node].mark &= !LET_STATED;
            planted.nodes[let_node].second = position(NodeKind::PointerRead);
        }),
        (&[Rule::InferredLet], &|planted| {
            let value = node_append(planted, boolean(1));
            let_bind(planted, LET_MUTABLE, value);
        }),
        (&[Rule::InferredLet, Rule::OperandTyped], &|planted| {
            let (left, right) = (node_append(planted, boolean(1)), node_append(planted, boolean(0)));
            let value = node_append(planted, equal(left, right));
            let_bind(planted, LET_MUTABLE, value);
        }),
        (&[Rule::PointerRead], &|planted| {
            let read = position(NodeKind::PointerRead);
            let right = node_append(planted, boolean(1));
            let value = node_append(planted, equal(read, right));
            let_bind(planted, LET_STATED, value);
        }),
        // `let outer = ..; { let inner = ..; outer = &inner; }` as a function's body.
        (&[Rule::Lifetime], &|planted| {
            let (outer, inner) = (0, 1);
            let entry = planted.type_entry(pointer).expect("the pointer read's type exists");
            let pointee = TypeIndex(entry.target);
            let node = |kind: NodeKind, type_index: TypeIndex, first: u32, second: u32| Node {
                kind,
                mark: if kind == NodeKind::Let { LET_STATED | LET_MUTABLE } else { 0 },
                type_index,
                first,
                second,
            };
            let list_append = |planted: &mut Program, items: &[u32]| {
                let start = planted.extra.len() as u32;
                planted.extra.push(items.len() as u32);
                planted.extra.extend(items);
                start
            };
            let value = node_append(planted, untyped(pointee, 0));
            let let_inner = node_append(planted, node(NodeKind::Let, pointee, inner, value));
            let target = node_append(planted, node(NodeKind::Binding, pointee, inner, NONE));
            let address = node_append(planted, node(NodeKind::Address, pointer, target, NONE));
            let place = node_append(planted, node(NodeKind::Binding, pointer, outer, NONE));
            let assign = node_append(planted, node(NodeKind::Assign, TypeIndex::NONE, place, address));
            let inner_body = list_append(planted, &[let_inner, assign]);
            let block = node_append(planted, node(NodeKind::Block, TypeIndex::NONE, NONE, inner_body));
            let let_outer = node_append(planted, node(NodeKind::Let, pointer, outer, value));
            let body = list_append(planted, &[let_outer, block]);
            let function = planted.functions.iter_mut().rfind(|function| function.kind != FunctionKind::CImport);
            function.expect("a program has a function").body = body;
        }),
        (&[Rule::LoopLimit], &|planted| {
            let looped = planted.nodes[position(NodeKind::Loop) as usize];
            let limit = planted.extra[looped.first as usize + 1];
            planted.nodes[limit as usize] = untyped(TypeIndex::U64, LOOP_LIMIT_MAX as u32 + 1);
        }),
    ];
    for (rules, plant) in plants {
        let mut planted = program.clone();
        plant(&mut planted);
        let broken: Vec<Rule> = Soundness::check(&planted).into_iter().map(|(rule, _)| rule).collect();
        for rule in rules {
            assert!(broken.contains(rule), "the walk misses a planted {rule:?}: {broken:?}");
        }
    }
}

#[test]
fn generate_print_gives_the_source_and_reports_a_malformed_tree() {
    let program = (0..)
        .map(|seed| program_generate(Seed(seed), &OPTIONS))
        .find(|program| {
            program.nodes.iter().any(|node| operator_symbol(node.kind).is_some())
                && program.nodes.iter().any(|node| node.kind == NodeKind::Let)
        })
        .expect("some seed generates an operator and a `let`");
    assert_eq!(program_print(&program), Ok(program.source.clone()));

    let mut nameless = program.clone();
    nameless.scope_name = NameIndex(NONE);
    assert_eq!(program_print(&nameless), Err(Malformed::Missing { table: "name", index: NONE }));

    let mut truncated = program.clone();
    truncated.nodes.clear();
    assert!(matches!(program_print(&truncated), Err(Malformed::Missing { table: "node" | "list", .. })));

    let operator = program.nodes.iter().position(|node| operator_symbol(node.kind).is_some()).expect("found") as u32;
    let mut cyclic = program.clone();
    cyclic.nodes[operator as usize].first = operator;
    assert_eq!(program_print(&cyclic), Err(Malformed::Cycle { node: operator }));

    let mut misplaced = program.clone();
    let statement = misplaced.nodes.iter().position(|node| node.kind == NodeKind::Let).expect("found") as u32;
    misplaced.nodes[operator as usize].second = statement;
    assert_eq!(program_print(&misplaced), Err(Malformed::Misplaced { node: statement }));

    let mut texts_lost = program;
    texts_lost.names = Default::default();
    assert!(matches!(program_print(&texts_lost), Err(Malformed::Missing { table: "name", .. })));
}

/// A word that lands in a table's range as often as past it: below twice `length`, or any `u32` one time in four.
fn word_corrupt(random: &mut Random, length: usize) -> u32 {
    if random.below(4) == 0 { random.next_u64() as u32 } else { random.below(2 * length as u64 + 2) as u32 }
}

/// Overwrites `edits` random entries of the tables a reducer edits, each field with a random word or a kind taken
/// from another node, the shape of a reducer's careless edit.
fn program_corrupt(program: &mut Program, random: &mut Random, edits: u32) {
    let kinds: Vec<NodeKind> = program.nodes.iter().map(|node| node.kind).collect();
    for _ in 0..edits {
        let nodes = program.nodes.len();
        match random.below(9) {
            0 if nodes > 0 => {
                let at = random.below(nodes as u64) as usize;
                program.nodes[at].kind = kinds[random.below(kinds.len() as u64) as usize];
            }
            1 if nodes > 0 => {
                let at = random.below(nodes as u64) as usize;
                program.nodes[at].first = word_corrupt(random, nodes);
            }
            2 if nodes > 0 => {
                let at = random.below(nodes as u64) as usize;
                program.nodes[at].second = word_corrupt(random, nodes.max(program.extra.len()));
            }
            3 if nodes > 0 => {
                let at = random.below(nodes as u64) as usize;
                program.nodes[at].mark = random.next_u64() as u8;
            }
            4 if !program.extra.is_empty() => {
                let at = random.below(program.extra.len() as u64) as usize;
                program.extra[at] = word_corrupt(random, nodes.max(program.extra.len()));
            }
            5 if !program.types.is_empty() => {
                let at = random.below(program.types.len() as u64) as usize;
                program.types[at].target = word_corrupt(random, program.types.len());
            }
            6 if !program.names.ends.is_empty() => {
                let at = random.below(program.names.ends.len() as u64) as usize;
                program.names.ends[at] = word_corrupt(random, program.names.bytes.len());
            }
            7 if !program.texts.ends.is_empty() => {
                let at = random.below(program.texts.ends.len() as u64) as usize;
                program.texts.ends[at] = word_corrupt(random, program.texts.bytes.len());
            }
            8 if nodes > 0 => {
                let at = random.below(nodes as u64) as usize;
                program.nodes[at].type_index = TypeIndex(word_corrupt(random, program.types.len()));
            }
            _ => {}
        }
    }
}

#[test]
fn generate_print_reports_a_corrupted_tree_without_panicking() {
    let test = SeededTest {
        target: "fuzz",
        name: "generate_print_reports_a_corrupted_tree_without_panicking",
        seeds_full: 1000,
    };
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let mut program = program_generate(seed, &OPTIONS);
        let edits = random.below(8) as u32 + 1;
        program_corrupt(&mut program, &mut random, edits);
        // The print returns, a source or the report of what is malformed; a panic fails the seed.
        let _ = program_print(&program);
        Ok(())
    });
}

/// The reducer shrinks a generated program's choices to the smallest program that still has a `loop`, COMPILER_SPEC,
/// Fuzzing: the generator's sequences are the reducer's input.
#[test]
fn the_reducer_shrinks_a_generated_program_to_the_smallest_with_a_loop() {
    let has_loop = |source: &[u8]| source.windows(5).any(|window| window == b"loop ");
    let seed = (0..1_000).map(Seed).find(|&seed| has_loop(&program_generate(seed, &OPTIONS).source));
    let seed = seed.expect("a seed below 1000 generates a `loop`");
    let program = program_generate(seed, &OPTIONS);
    let replay = |choices: &[u32]| Some(program_replay(choices, &OPTIONS).source);
    let reduction = choices_shrink(&program.choices, replay, has_loop, &ReduceOptions::STANDARD)
        .expect("the generated program has its loop");
    let text = String::from_utf8_lossy(&reduction.program).into_owned();
    assert!(has_loop(&reduction.program), "{text}");
    assert!(reduction.program.len() < program.source.len(), "{text} is smaller");
    let pinned = "scope generated_1;\n\nconst Reading2 := struct {\n    sensor_3: u8;\n};\n\nconst main := fn() {\n    let total_5: u8 = 0;\n    loop limit iterations 1 {\n        switch b8.(false) {\n            case true: {\n                break;\n            };\n            case false: {};\n        }\n    }\n};\n\nconst compute_4 := fn() {};\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n";
    assert_eq!(text, pinned);
}
