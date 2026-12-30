//! The reference evaluator of the control forms, R-275: runs a function's body as written, `if`, `while`, `for`,
//! `let ... else`, `and`, `or` and `not` by their own rules, or in core forms, `switch` and `loop` with the names and
//! jumps the expansion gave, so that `expand_compare` holds the two to one run. It knows `b8`, integers,
//! options, tuples, structs and ranges; a call logs its name and arguments and answers from the seed, so the log is
//! the order of evaluation. Anything else is `Stop::Unsupported`.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;

use frontend::database::{Database, DeclarationSyntax, SourceFile};
use frontend::diagnostic::{Code, Diagnostic, FileId, Severity, Span};
use frontend::expand::{Expanded, Use};
use frontend::loader::Loaded;
use frontend::syntax::{self, NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind};
use harness::sim::{Seed, draw_hash};

use crate::targets::{CHECK_PATH, input_load};

/// The calls one run logs before it ends, and the nodes it evaluates before the evaluator gives up on it.
const CALLS_MAX: usize = 200;
const STEPS_MAX: u32 = 200_000;
/// How deep the evaluator recurses.
const DEPTH_MAX: u32 = 100;
/// How much further a body in core forms may go, since one form is several nodes there.
const CORE_FACTOR: u32 = 8;
/// The bound of `until` in `USER_FORMS`.
const UNTIL_BOUND: i64 = 4;

/// What a constant beside the functions ends with.
pub const NO_BODY: &str = "a declaration without a body";

/// What ends a run past `STEPS_MAX` or `DEPTH_MAX`.
pub const LONG_RUN: &str = "a run too long or too deep";

/// Forms of a program's own, R-268, which `Evaluator::form` runs by what they say: a quote that holds forms, a loop
/// that owns its body, a lazy operand spliced twice, two eager ones, spliced out of order and one of them twice, beside
/// a name of the scope that declares them, an eager one the quote never splices or leaves before, a guard and an `else`
/// handed on to an `if`, a pattern's names as a statement beside another, as an argument, and as one before an eager
/// operand that may write them, a quote that discards its operand's value, and one of a form that declares, itself
/// ending in `;`.
pub const USER_FORMS: &str = "const meta := scope \"std/meta\";
const FACTOR := 3;
const (unless _ {_}) := fn(condition: b8, $body: meta.Code) -> meta.Code {
    return quote { if not $condition { $body } };
};
const (until _ {_}) := fn($condition: meta.Code, $body: meta.LoopBody) -> meta.Code {
    return quote { while not $condition limit iterations 4 { $body } };
};
const (twice {_}) := fn($body: meta.Code) -> meta.Code {
    return quote { $body; $body; };
};
const (weigh _ against _) := fn(first: u32, second: u32) -> meta.Code {
    return quote { $second * FACTOR + $first * $first };
};
const (drop _ {_}) := fn(value: u32, $body: meta.Code) -> meta.Code {
    return quote { $body };
};
const (late _ past _) := fn(value: u32, $stop: meta.Code) -> meta.Code {
    return quote { switch $stop { case true: { return; }; case _: {}; } $value };
};
const (last _) := fn(value: u32) -> meta.Code {
    return quote { switch FACTOR { case 3: { return; }; case _: {}; } $value };
};
const (when let _ := _ and _ {_}) := fn(
    $binding: meta.Pattern, value: $T, $guard: meta.Code, $body: meta.Code
) -> meta.Code {
    return quote { if let $binding := $value and $guard { $body } };
};
const (when _ and _ {_}) := fn($condition: meta.Code, $guard: meta.Code, $body: meta.Code) -> meta.Code {
    return quote { if $guard and $condition { $body } };
};
const (either _ {_} or_else _) := fn(condition: b8, $body: meta.Code, $rest: meta.Code) -> meta.Code {
    return quote { if $condition { $body } else $rest };
};
const (take _ from _) := fn($binding: meta.Pattern, value: $T) -> meta.Code {
    return quote { switch $value { case $binding: { seen(); $binding; }; case _: {}; } };
};
const (hand _ from _) := fn($binding: meta.Pattern, value: $T) -> meta.Code {
    return quote { switch $value { case $binding: { use($binding); }; case _: {}; } };
};
const (pair _ beside _) := fn($binding: meta.Pattern, value: u32) -> meta.Code {
    return quote { use($binding, $value) };
};
const (quiet {_}) := fn($body: meta.Code) -> meta.Code {
    return quote { $body; };
};
const (fasten _ to _) := fn($binding: meta.Pattern, value: $T) -> meta.Code {
    return quote { let $binding := $value; };
};
const (tie _ to _) := fn($binding: meta.Pattern, $value: meta.Code) -> meta.Code {
    return quote { fasten $binding to $value; };
};
";

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Value {
    Unit,
    Boolean(bool),
    Integer(i64),
    None,
    Some(Box<Value>),
    Tuple(Vec<Value>),
    Struct(BTreeMap<String, Value>),
    Range(i64, i64),
}

/// Why an evaluation left the expression it was in.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Stop {
    /// A `break` or `continue` of the loop or block at this node.
    Break(NodeIndex, Value),
    Continue(NodeIndex),
    Return(Value),
    /// A `limit` passed, R-067.
    Trap,
    /// `CALLS_MAX` calls are logged.
    Enough,
    Unsupported(&'static str),
    /// A path reaches the end of a `let`'s `else`, R-212, which the expansion marks for the checker.
    ElseEnds,
    /// The program is wrong in what the checker alone knows: a name nothing binds, a write to an immutable name, a
    /// value of the wrong kind.
    Wrong(String),
}

/// What one run did: the calls in order and how it ended.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Run {
    pub calls: Vec<String>,
    pub end: Stop,
    /// The leading words of the forms it ran, none in a core body.
    pub forms: BTreeSet<String>,
}

struct Local {
    name: Vec<u8>,
    mark: u32,
    value: Value,
    mutable: bool,
    constant: bool,
}

/// A loop or labelled block open in the program as written, with its names.
struct Open {
    node: NodeIndex,
    names: Vec<Vec<u8>>,
    is_loop: bool,
}

struct Evaluator<'run> {
    tree: &'run SyntaxTree,
    source: &'run [u8],
    /// The expansion of a body in core forms, `None` for one as written.
    core: Option<&'run Expanded>,
    constants: &'run BTreeMap<String, i64>,
    /// The uses the expansion replaces, the calls of macros among them.
    uses: &'run [Use],
    /// Whether the program declares `USER_FORMS`.
    user_forms: bool,
    seed: u64,
    locals: Vec<Local>,
    open: Vec<Open>,
    calls: Vec<String>,
    forms: BTreeSet<String>,
    /// Inside the pattern of a `let` without an `else`, which no value may fail.
    must_match: bool,
    steps_left: u32,
    depth_left: u32,
}

/// Runs a declaration's function body, as written or, with `core`, in core forms, over the file's integer constants;
/// `uses` what the expansion replaces, `user_forms` when the program declares `USER_FORMS`.
pub fn body_run(
    syntax: &DeclarationSyntax,
    core: Option<&Expanded>,
    constants: &BTreeMap<String, i64>,
    uses: &[Use],
    user_forms: bool,
    seed: u64,
) -> Run {
    let factor = if core.is_some() { CORE_FACTOR } else { 1 };
    let mut evaluator = Evaluator {
        tree: &syntax.tree,
        source: &syntax.source,
        core,
        constants,
        uses,
        user_forms,
        seed,
        locals: Vec::new(),
        open: Vec::new(),
        calls: Vec::new(),
        forms: BTreeSet::new(),
        must_match: false,
        steps_left: STEPS_MAX * factor,
        depth_left: DEPTH_MAX * factor,
    };
    let end = match evaluator.body().map(|body| evaluator.expression(body)) {
        Some(Ok(value)) => Stop::Return(value),
        Some(Err(stop)) => stop,
        None => Stop::Unsupported(NO_BODY),
    };
    Run { calls: evaluator.calls, end, forms: evaluator.forms }
}

type Answer = Result<Value, Stop>;

fn wrong<T>(what: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Wrong(what.into()))
}

impl Evaluator<'_> {
    fn body(&self) -> Option<NodeIndex> {
        let tree = self.tree;
        let root = SyntaxTree::ROOT;
        let declaration = if tree.kind(root) == NodeKind::Annotated { tree.slot(root, 1)? } else { root };
        let function = tree.slot(declaration, 2).filter(|&value| tree.kind(value) == NodeKind::Function)?;
        tree.slot(function, 5)
    }

    fn text(&self, node: NodeIndex) -> &[u8] {
        let range = self.tree.byte_range(node);
        &self.source[range.start as usize..range.end as usize]
    }

    fn word(&self, node: NodeIndex) -> &[u8] {
        self.tree.tokens.text(self.tree.main_token(node), self.source)
    }

    fn name(&self, node: NodeIndex) -> String {
        String::from_utf8_lossy(self.text(node)).into_owned()
    }

    fn mark(&self, node: NodeIndex) -> u32 {
        self.core.map_or(0, |core| core.mark(node))
    }

    fn slots(&self, node: NodeIndex) -> Vec<NodeIndex> {
        self.tree.children(node).collect()
    }

    fn local(&mut self, node: NodeIndex) -> Option<&mut Local> {
        let mark = self.mark(node);
        let range = self.tree.byte_range(node);
        let name = &self.source[range.start as usize..range.end as usize];
        self.locals.iter_mut().rev().find(|local| local.mark == mark && local.name == name)
    }

    /// A call logs itself and answers by its name's first letter: `b` a `b8`, `n` an integer, `o` an option, `t` a
    /// pair, `s` a struct of a `level` and an optional `port`, any other nothing.
    fn call(&mut self, name: &str, arguments: &[Value]) -> Answer {
        if self.calls.len() == CALLS_MAX {
            return Err(Stop::Enough);
        }
        let call = self.calls.len() as u64;
        self.calls.push(format!("{name}{arguments:?}"));
        let [first, second] = [0, 1].map(|draw| Value::Integer((draw_hash(Seed(self.seed), call, draw) % 5) as i64));
        let option = |value: Value| if value == Value::Integer(0) { Value::None } else { Value::Some(Box::new(value)) };
        Ok(match name.as_bytes().first() {
            Some(b'b') => Value::Boolean(first < Value::Integer(3)),
            Some(b'n') => first,
            Some(b'o') => option(first),
            Some(b't') => Value::Tuple(vec![first, second]),
            Some(b's') => Value::Struct([("level".to_owned(), first), ("port".to_owned(), option(second))].into()),
            _ => Value::Unit,
        })
    }

    fn truth(&mut self, node: NodeIndex) -> Result<bool, Stop> {
        match self.expression(node)? {
            Value::Boolean(value) => Ok(value),
            value => wrong(format!("{value:?} is no condition")),
        }
    }

    fn expression(&mut self, node: NodeIndex) -> Answer {
        if self.steps_left == 0 || self.depth_left == 0 {
            return Err(Stop::Unsupported(LONG_RUN));
        }
        self.steps_left -= 1;
        self.depth_left -= 1;
        let answer = self.expression_run(node);
        self.depth_left += 1;
        answer
    }

    fn expression_run(&mut self, node: NodeIndex) -> Answer {
        match self.tree.kind(node) {
            NodeKind::Number => match self.name(node).parse() {
                Ok(value) => Ok(Value::Integer(value)),
                Err(_) => Err(Stop::Unsupported("a number")),
            },
            NodeKind::Boolean => Ok(Value::Boolean(self.text(node) == b"true")),
            NodeKind::Identifier => match self.local(node).map(|local| local.value.clone()) {
                Some(value) => Ok(value),
                None => match self.constants.get(&self.name(node)) {
                    Some(&value) => Ok(Value::Integer(value)),
                    None => wrong(format!("nothing binds `{}`", self.name(node))),
                },
            },
            NodeKind::EnumLiteral if self.text(node) == b".none" => Ok(Value::None),
            NodeKind::Paren => self.tree.slot(node, 0).map_or(Ok(Value::Unit), |inner| self.expression(inner)),
            NodeKind::Tuple => {
                let values: Result<Vec<Value>, Stop> =
                    self.slots(node).into_iter().map(|item| self.expression(item)).collect();
                Ok(Value::Tuple(values?))
            }
            NodeKind::Call => self.call_run(node),
            NodeKind::Chain => {
                let slots = self.slots(node);
                self.chain(&slots)
            }
            NodeKind::Block => self.block(node),
            NodeKind::LabeledBlock => {
                let label = self.tree.slot(node, 0).map(|label| self.text(label).to_vec());
                self.open.push(Open { node, names: label.into_iter().collect(), is_loop: false });
                let answer = self.tree.slot(node, 1).map_or(Ok(Value::Unit), |block| self.expression(block));
                self.open.pop();
                match answer {
                    Err(Stop::Break(target, value)) if target == node => Ok(value),
                    answer => answer,
                }
            }
            NodeKind::Loop => self.loop_run(node),
            NodeKind::Switch => self.switch(node),
            NodeKind::Form if self.core.is_none() => self.form(node),
            _ => Err(Stop::Unsupported("an expression")),
        }
    }

    fn call_run(&mut self, node: NodeIndex) -> Answer {
        // As written, a macro's call stands for code that only its expansion knows.
        if self.core.is_none() && self.uses.iter().any(|found| found.piece.node == node) {
            return Err(Stop::Unsupported("a macro's call"));
        }
        let (Some(callee), Some(list)) = (self.tree.slot(node, 0), self.tree.slot(node, 1)) else {
            return Err(Stop::Unsupported("a call"));
        };
        if self.tree.kind(callee) == NodeKind::Member {
            // The two steps of a walk, R-059, which only a core body calls.
            let Some(object) = self.tree.slot(callee, 0) else { return Err(Stop::Unsupported("a member")) };
            return match (self.text(callee).ends_with(b".walk"), self.text(callee).ends_with(b".next")) {
                (true, _) => self.expression(object),
                (_, true) => match self.local(object) {
                    Some(Local { value: Value::Range(next, end), mutable: true, .. }) => Ok(if *next < *end {
                        *next += 1;
                        Value::Some(Box::new(Value::Integer(*next - 1)))
                    } else {
                        Value::None
                    }),
                    _ => wrong("`next` of no walk"),
                },
                _ => Err(Stop::Unsupported("a method")),
            };
        }
        let arguments: Result<Vec<Value>, Stop> =
            self.slots(list).into_iter().map(|argument| self.expression(argument)).collect();
        let mut arguments = arguments?;
        match self.tree.kind(callee) {
            NodeKind::EnumLiteral if self.text(callee) == b".some" && arguments.len() == 1 => {
                Ok(Value::Some(Box::new(arguments.remove(0))))
            }
            NodeKind::Identifier => {
                let name = self.name(callee);
                self.call(&name, &arguments)
            }
            _ => Err(Stop::Unsupported("a callee")),
        }
    }

    /// A chain by precedence, loosest first: the assignment, `or`, `and`, `not`, comparisons, the range, sums and
    /// products, R-269, all but `not` associating left.
    fn chain(&mut self, slots: &[NodeIndex]) -> Answer {
        const LEVELS: [&[&[u8]]; 7] = [
            &[b"or"],
            &[b"and"],
            &[b"not"],
            &[b"<", b">", b"<=", b">=", b"==", b"!="],
            &[b".."],
            &[b"+", b"-"],
            &[b"*"],
        ];
        if let [one] = slots {
            return self.expression(*one);
        }
        let is_operator = |node: NodeIndex| self.tree.kind(node) == NodeKind::Operator;
        if let [target, assign, value @ ..] = slots
            && is_operator(*assign)
            && self.text(*assign) == b"="
        {
            let value = self.chain(value)?;
            return self.assign(*target, value);
        }
        let holds = |word: &[u8]| slots.iter().any(|&node| is_operator(node) && self.text(node) == word);
        if holds(b"or") && holds(b"and") {
            return Err(Stop::Unsupported("`and` beside `or`"));
        }
        for level in LEVELS {
            let mut at = slots.iter().rposition(|&node| is_operator(node) && level.contains(&self.text(node)));
            if level[0] == b"not" {
                at = at.filter(|_| is_operator(slots[0]) && self.text(slots[0]) == b"not").map(|_| 0);
            }
            let Some(at) = at else { continue };
            let operator = self.text(slots[at]).to_vec();
            if operator == b"not" {
                let value = self.chain(&slots[1..])?;
                return if let Value::Boolean(value) = value { Ok(Value::Boolean(!value)) } else { wrong("`not`") };
            }
            let left = self.chain(&slots[..at])?;
            if let (Value::Boolean(value), b"and" | b"or") = (&left, operator.as_slice())
                && *value == (operator == b"or")
            {
                return Ok(left);
            }
            let right = self.chain(&slots[at + 1..])?;
            return Ok(match (left, right, operator.as_slice()) {
                (Value::Boolean(_), Value::Boolean(right), b"and" | b"or") => Value::Boolean(right),
                (left, right, b"==") => Value::Boolean(left == right),
                (left, right, b"!=") => Value::Boolean(left != right),
                (Value::Integer(left), Value::Integer(right), operator) => match operator {
                    b"<" => Value::Boolean(left < right),
                    b">" => Value::Boolean(left > right),
                    b"<=" => Value::Boolean(left <= right),
                    b">=" => Value::Boolean(left >= right),
                    b".." => Value::Range(left, right),
                    b"+" => Value::Integer(left.wrapping_add(right)),
                    b"-" => Value::Integer(left.wrapping_sub(right)),
                    _ => Value::Integer(left.wrapping_mul(right)),
                },
                (left, right, _) => return wrong(format!("an operator over {left:?} and {right:?}")),
            });
        }
        Err(Stop::Unsupported("an operator"))
    }

    fn assign(&mut self, target: NodeIndex, value: Value) -> Answer {
        let name = self.name(target);
        match self.local(target) {
            Some(local) if local.mutable => local.value = value.clone(),
            Some(_) => return wrong(format!("`{name}` is written and is no `mut`")),
            None => return wrong(format!("nothing binds `{name}`, which is written")),
        }
        // A write is part of the log, so two runs agree on what each name holds.
        self.call("write", &[value])
    }

    /// Runs `inside` and drops the locals it bound.
    fn scoped(&mut self, inside: impl FnOnce(&mut Self) -> Answer) -> Answer {
        let count = self.locals.len();
        let answer = inside(self);
        self.locals.truncate(count);
        answer
    }

    fn block(&mut self, node: NodeIndex) -> Answer {
        let value = self.scoped(|evaluator| {
            let mut value = Value::Unit;
            for statement in evaluator.slots(node) {
                value = evaluator.statement(statement)?;
            }
            Ok(value)
        })?;
        if self.core.is_some_and(|core| core.leaving_block(node).is_some()) { Err(Stop::ElseEnds) } else { Ok(value) }
    }

    fn statement(&mut self, node: NodeIndex) -> Answer {
        let tree = self.tree;
        match tree.kind(node) {
            NodeKind::ExpressionStatement => {
                let value = tree.slot(node, 0).map_or(Ok(Value::Unit), |inner| self.expression(inner))?;
                let ends = tree.tokens.kind(tree.last_token(node)) == TokenKind::Semicolon;
                Ok(if ends { Value::Unit } else { value })
            }
            NodeKind::Return => {
                let value = tree.slot(node, 0).map_or(Ok(Value::Unit), |value| self.expression(value))?;
                Err(Stop::Return(value))
            }
            NodeKind::Break | NodeKind::Continue => {
                let value = tree.slot(node, 1).map_or(Ok(Value::Unit), |value| self.expression(value))?;
                let Some(target) = self.jump_target(node) else { return wrong("a jump leaves nothing") };
                Err(if tree.kind(node) == NodeKind::Break {
                    Stop::Break(target, value)
                } else {
                    Stop::Continue(target)
                })
            }
            NodeKind::Declaration => self.declaration(node),
            _ => Err(Stop::Unsupported("a statement")),
        }
    }

    /// The expansion's answer in a core body, and as written the innermost loop or the one of that name, R-230.
    fn jump_target(&self, node: NodeIndex) -> Option<NodeIndex> {
        if let Some(core) = self.core {
            return core.jump_target(node);
        }
        let label = self.tree.slot(node, 0).map(|label| self.text(label));
        let found = self.open.iter().rev().find(|open| match label {
            Some(label) => open.names.iter().any(|name| name == label),
            None => open.is_loop,
        });
        found.map(|open| open.node)
    }

    fn declaration(&mut self, node: NodeIndex) -> Answer {
        let tree = self.tree;
        let (Some(pattern), Some(value)) = (tree.slot(node, 0), tree.slot(node, 2)) else {
            return Err(Stop::Unsupported("a declaration"));
        };
        let words = tree.main_token(node).0..tree.main_token(pattern).0;
        let has = |word| words.clone().any(|token| tree.tokens.kinds[token as usize] == word);
        let (constant, mutable) = (has(TokenKind::Const), has(TokenKind::Mut));
        let value = self.expression(value)?;
        let count = self.locals.len();
        if constant {
            self.bind(pattern, value, false, true);
            return Ok(Value::Unit);
        }
        let otherwise = tree.slot(node, 4);
        self.must_match = otherwise.is_none();
        let fits = self.matches(pattern, &value, mutable, false);
        self.must_match = false;
        match (fits?, otherwise) {
            (true, _) => Ok(Value::Unit),
            (false, Some(otherwise)) => {
                self.locals.truncate(count);
                self.expression(otherwise)?;
                Err(Stop::ElseEnds)
            }
            (false, None) => wrong("a pattern of a plain `let` does not fit"),
        }
    }

    fn bind(&mut self, name: NodeIndex, value: Value, mutable: bool, constant: bool) {
        let (text, mark) = (self.text(name).to_vec(), self.mark(name));
        self.locals.push(Local { name: text, mark, value, mutable, constant });
    }

    /// Matches a value, binding the pattern's names, R-212; `is_field` for the bare names of a `.{ }`.
    fn matches(&mut self, pattern: NodeIndex, value: &Value, mutable: bool, is_field: bool) -> Result<bool, Stop> {
        let tree = self.tree;
        match (tree.kind(pattern), value) {
            (NodeKind::Identifier, _) if self.text(pattern) == b"_" => Ok(true),
            (NodeKind::Identifier, _) => {
                let local = self.local(pattern).filter(|local| local.constant).map(|local| local.value.clone());
                let constant = local.or_else(|| self.constants.get(&self.name(pattern)).map(|&it| Value::Integer(it)));
                match constant.filter(|_| !is_field) {
                    Some(_) if self.must_match => wrong("a constant in the pattern of a plain `let`"),
                    Some(constant) => Ok(constant == *value),
                    None => {
                        self.bind(pattern, value.clone(), mutable, false);
                        Ok(true)
                    }
                }
            }
            (NodeKind::Paren, _) => match tree.slot(pattern, 0) {
                Some(inner) => self.matches(inner, value, mutable, false),
                None => Err(Stop::Unsupported("a pattern")),
            },
            (NodeKind::WholePattern, _) => {
                let (Some(name), Some(inner)) = (tree.slot(pattern, 0), tree.slot(pattern, 1)) else {
                    return Err(Stop::Unsupported("a pattern"));
                };
                self.bind(name, value.clone(), mutable, false);
                self.matches(inner, value, mutable, false)
            }
            (NodeKind::EnumLiteral, _) => Ok(match self.text(pattern) {
                b".none" => *value == Value::None,
                b".some" => matches!(value, Value::Some(_)),
                _ => return Err(Stop::Unsupported("a variant")),
            }),
            (NodeKind::Call, _) => {
                let argument = tree.slot(pattern, 1).and_then(|list| tree.slot(list, 0));
                match (value, argument) {
                    (Value::Some(payload), Some(argument)) => self.matches(argument, payload, mutable, false),
                    (Value::None, _) => Ok(false),
                    _ => Err(Stop::Unsupported("a variant's pattern")),
                }
            }
            (NodeKind::Tuple, Value::Tuple(values)) => {
                for (part, value) in self.slots(pattern).into_iter().zip(values) {
                    if !self.matches(part, value, mutable, false)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (NodeKind::Literal, Value::Struct(fields)) => {
                for item in tree.slot(pattern, 1).map(|items| self.slots(items)).unwrap_or_default() {
                    let slots = self.slots(item);
                    let (name, part, is_field) = match (tree.kind(item), &slots[..]) {
                        (NodeKind::Chain, [name, _, part]) => (*name, *part, false),
                        _ => (item, item, true),
                    };
                    let Some(value) = fields.get(&self.name(name)) else { return wrong("no such field") };
                    if !self.matches(part, value, mutable, is_field)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (NodeKind::Number | NodeKind::Boolean, _) => Ok(self.expression(pattern)? == *value),
            _ => Err(Stop::Unsupported("a pattern")),
        }
    }

    fn is_let(&self, node: NodeIndex) -> bool {
        self.tree.kind(node) == NodeKind::LetOperand
    }

    fn is_and(&self, node: NodeIndex) -> bool {
        self.tree.kind(node) == NodeKind::Operator && self.text(node) == b"and"
    }

    /// The entries of a condition joined by `and`, in order up to the first that fails, R-276.
    fn entries(&mut self, slots: &[NodeIndex]) -> Result<bool, Stop> {
        let entries: Vec<Vec<NodeIndex>> = slots.split(|&slot| self.is_and(slot)).map(<[NodeIndex]>::to_vec).collect();
        for entry in entries {
            let holds = match entry[..] {
                [entry] => self.condition(entry)?,
                _ => match self.chain(&entry)? {
                    Value::Boolean(holds) => holds,
                    value => return wrong(format!("{value:?} is no condition")),
                },
            };
            if !holds {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// A form's or a guard's condition, a `let` binding its names until the caller drops them.
    fn condition(&mut self, node: NodeIndex) -> Result<bool, Stop> {
        let slots = self.slots(node);
        if self.tree.kind(node) == NodeKind::Chain && slots.iter().any(|&slot| self.is_let(slot)) {
            return self.entries(&slots);
        }
        match (self.is_let(node), self.tree.slot(node, 0), self.tree.slot(node, 1)) {
            (true, Some(pattern), Some(value)) => {
                let value = self.expression(value)?;
                self.matches(pattern, &value, false, false)
            }
            _ => self.truth(node),
        }
    }

    fn switch(&mut self, node: NodeIndex) -> Answer {
        let slots = self.slots(node);
        let Some((&scrutinee, cases)) = slots.split_first() else { return Err(Stop::Unsupported("a switch")) };
        let value = self.expression(scrutinee)?;
        for &case in cases {
            let (guards, rest): (Vec<_>, Vec<_>) =
                self.slots(case).into_iter().partition(|&part| self.tree.kind(part) == NodeKind::Guard);
            let Some((&block, patterns)) = rest.split_last() else { return Err(Stop::Unsupported("a case")) };
            for &pattern in patterns {
                let count = self.locals.len();
                let mut fits = self.matches(pattern, &value, false, false)?;
                for condition in guards.iter().flat_map(|&guard| self.slots(guard)).collect::<Vec<_>>() {
                    fits = fits && self.condition(condition)?;
                }
                if fits {
                    let answer = self.expression(block);
                    self.locals.truncate(count);
                    return answer;
                }
                self.locals.truncate(count);
            }
        }
        wrong(format!("no case takes {value:?}"))
    }

    /// The most back edges a `limit` clause's words and operands allow, R-067.
    fn bound(&mut self, clause: &[NodeIndex]) -> Result<i64, Stop> {
        match clause {
            [none] if self.text(*none) == b"none" => Ok(i64::MAX),
            [word, count] if self.text(*word) == b"iterations" => match self.expression(*count)? {
                Value::Integer(count) => Ok(count),
                _ => wrong("a bound that is no integer"),
            },
            _ => Err(Stop::Unsupported("a bound")),
        }
    }

    /// Runs an iteration until one ends the loop at `node`; `iteration` answers whether another follows.
    fn iterate(
        &mut self,
        node: NodeIndex,
        bound: i64,
        mut iteration: impl FnMut(&mut Self) -> Result<bool, Stop>,
    ) -> Answer {
        let mut edges = 0;
        loop {
            if self.steps_left == 0 {
                return Err(Stop::Unsupported(LONG_RUN));
            }
            self.steps_left -= 1;
            let count = self.locals.len();
            let goes_on = iteration(self);
            self.locals.truncate(count);
            match goes_on {
                Ok(false) => return Ok(Value::Unit),
                Err(Stop::Break(target, _)) if target == node => return Ok(Value::Unit),
                Ok(true) => {}
                Err(Stop::Continue(target)) if target == node => {}
                Err(stop) => return Err(stop),
            }
            edges += 1;
            if edges > bound {
                return Err(Stop::Trap);
            }
        }
    }

    /// Runs a loop's body as inside that loop.
    fn loop_body(&mut self, node: NodeIndex, names: &[Vec<u8>], block: NodeIndex) -> Result<bool, Stop> {
        self.open.push(Open { node, names: names.to_vec(), is_loop: true });
        let answer = self.expression(block);
        self.open.pop();
        answer.map(|_| true)
    }

    fn loop_run(&mut self, node: NodeIndex) -> Answer {
        let part = |slot: usize| self.tree.slot(node, slot);
        let Some(block) = part(2) else { return Err(Stop::Unsupported("a loop")) };
        let names: Vec<Vec<u8>> = part(0).map(|label| self.text(label).to_vec()).into_iter().collect();
        let bound = match part(1).map(|limit| self.slots(limit)) {
            Some(clause) => self.bound(&clause)?,
            None => i64::MAX,
        };
        self.iterate(node, bound, |evaluator| evaluator.loop_body(node, &names, block))
    }

    fn form(&mut self, node: NodeIndex) -> Answer {
        let slots = self.slots(node);
        let label = self.tree.slot(slots[0], 0).map(|label| self.text(label).to_vec());
        self.forms.insert(String::from_utf8_lossy(self.word(slots[0])).into_owned());
        let (tree, source) = (self.tree, self.source);
        match (tree.tokens.text(tree.main_token(slots[0]), source), &slots[1..]) {
            (b"if", [condition, then, rest @ ..]) => {
                let count = self.locals.len();
                let holds = self.condition(*condition)?;
                if holds {
                    let answer = self.expression(*then);
                    self.locals.truncate(count);
                    return answer;
                }
                self.locals.truncate(count);
                rest.get(1).map_or(Ok(Value::Unit), |&otherwise| self.expression(otherwise))
            }
            (b"while", [condition, clause @ .., block]) => {
                let bound = match clause {
                    [] => i64::MAX,
                    [limit, ..] => self.bound(&self.slots(*limit))?,
                };
                let names: Vec<Vec<u8>> = label.into_iter().collect();
                self.iterate(node, bound, |evaluator| {
                    Ok(evaluator.condition(*condition)? && evaluator.loop_body(node, &names, *block)?)
                })
            }
            (b"for", [pattern, _, walked, block]) => {
                let Value::Range(mut next, end) = self.expression(*walked)? else { return wrong("a walk of no range") };
                let mut names: Vec<Vec<u8>> = label.into_iter().collect();
                names.push(self.text(*pattern).to_vec());
                self.iterate(node, i64::MAX, |evaluator| {
                    if next >= end {
                        return Ok(false);
                    }
                    next += 1;
                    if !evaluator.matches(*pattern, &Value::Integer(next - 1), false, false)? {
                        return wrong("a `for` pattern that may fail");
                    }
                    evaluator.loop_body(node, &names, *block)
                })
            }
            _ if !self.user_forms => Err(Stop::Unsupported("a form of the program's own")),
            (b"unless", [condition, block]) => match self.truth(*condition)? {
                true => Ok(Value::Unit),
                false => self.expression(*block),
            },
            (b"until", [condition, block]) => self.iterate(node, UNTIL_BOUND, |evaluator| {
                Ok(!evaluator.truth(*condition)? && evaluator.loop_body(node, &[], *block)?)
            }),
            (b"twice", [block]) => {
                self.expression(*block)?;
                self.expression(*block)?;
                Ok(Value::Unit)
            }
            (b"weigh", [first, _, second]) => match (self.expression(*first)?, self.expression(*second)?) {
                (Value::Integer(first), Value::Integer(second)) => {
                    let factor = self.constants.get("FACTOR").copied().unwrap_or_default();
                    Ok(Value::Integer(second.wrapping_mul(factor).wrapping_add(first.wrapping_mul(first))))
                }
                _ => wrong("a weight of no integers"),
            },
            (b"drop", [value, block]) => {
                self.expression(*value)?;
                self.expression(*block)
            }
            (b"late", [value, _, stop]) => {
                let value = self.expression(*value)?;
                if self.truth(*stop)? { Err(Stop::Return(Value::Unit)) } else { Ok(value) }
            }
            // `FACTOR` is 3, so the quote returns, the operand evaluated.
            (b"last", [value]) => {
                self.expression(*value)?;
                Err(Stop::Return(Value::Unit))
            }
            // The entries after the first, then the first one.
            (b"when", [chain, block]) if !self.slots(*chain).first().is_some_and(|&slot| self.is_let(slot)) => self
                .scoped(|evaluator| {
                    let slots = evaluator.slots(*chain);
                    let and = slots.iter().position(|&slot| evaluator.is_and(slot)).unwrap_or(slots.len() - 1);
                    let holds = evaluator.entries(&slots[and + 1..])? && evaluator.entries(&slots[..and])?;
                    if holds { evaluator.expression(*block) } else { Ok(Value::Unit) }
                }),
            (b"when", [chain, block]) => {
                self.scoped(
                    |evaluator| {
                        if evaluator.condition(*chain)? { evaluator.expression(*block) } else { Ok(Value::Unit) }
                    },
                )
            }
            (b"either", [condition, then, _, rest]) => {
                let taken = if self.truth(*condition)? { then } else { rest };
                self.expression(*taken)
            }
            (word @ (b"take" | b"hand"), [pattern, _, value]) => {
                let value = self.expression(*value)?;
                self.scoped(|evaluator| {
                    let from = evaluator.locals.len();
                    if !evaluator.matches(*pattern, &value, false, false)? {
                        return Ok(Value::Unit);
                    }
                    if word == b"take" {
                        return evaluator.call("seen", &[]);
                    }
                    let mut names: Vec<Value> = evaluator.locals[from..].iter().map(|it| it.value.clone()).collect();
                    let names = match names.len() {
                        0 => Value::Unit,
                        1 => names.remove(0),
                        _ => Value::Tuple(names),
                    };
                    evaluator.call("use", &[names])
                })
            }
            // The operand first, whatever of the names it writes.
            (b"pair", [pattern, _, value]) => {
                let value = self.expression(*value)?;
                let names = self.expression(*pattern)?;
                self.call("use", &[names, value])
            }
            (b"quiet", [block]) => self.expression(*block).map(|_| Value::Unit),
            // The names are the statement's own, so the block around it drops them.
            (b"tie", [pattern, _, value]) => {
                let value = self.expression(*value)?;
                self.must_match = true;
                let fits = self.matches(*pattern, &value, false, false);
                self.must_match = false;
                if fits? { Ok(Value::Unit) } else { wrong("a pattern of a plain `let` does not fit") }
            }
            _ => Err(Stop::Unsupported("a form")),
        }
    }
}

/// The core tree of every declaration of `source` against what it was written as: the tree's spans hold, a token the
/// user wrote has its text where its origin points, R-273, every `break` and `continue` has its target or a
/// diagnostic, every place a diagnostic names is in the text it names, the core text parses to the core tree, and the
/// body runs as it does as written: one order of calls, branches and jumps for each seed, and one end, that
/// of an `else` no path may leave through among them. What only the checker finds wrong runs in the core up to there.
/// Gives how many uses and runs it covered, or what broke first.
pub fn expand_compare(source: &[u8]) -> Result<ExpandCounts, String> {
    expand_loaded_compare(&input_load(source), source)
}

/// `expand_compare` over the loaded program of `source`.
pub(crate) fn expand_loaded_compare(loaded: &Loaded, source: &[u8]) -> Result<ExpandCounts, String> {
    let database = &loaded.database;
    let file = database.file(Path::new(CHECK_PATH)).ok_or("the input is held")?;
    let constants = integer_constants(database, file);
    let user_forms = source.windows(USER_FORMS.len()).any(|text| text == USER_FORMS.as_bytes());
    let mut uses = 0;
    let mut runs = 0;
    let mut else_ends = 0;
    let mut forms = BTreeSet::new();
    let mut unread = None;
    for &declaration in &database.file_summary(file).declarations {
        let (Some(expansion), Some(expanded)) = (database.expansion(declaration), database.expanded(declaration))
        else {
            continue;
        };
        uses += expansion.uses.len() as u64;
        let written = database.declaration_syntax(declaration).ok_or("an expanded declaration has a copy")?;
        let core = &expanded.syntax;
        core.tree.spans_walk(|_| {})?;
        if expanded.origins.len() != core.tree.tokens.count() as usize {
            return Err("the origins and the tokens differ in number".to_owned());
        }
        for (index, origin) in expanded.origins.iter().enumerate().filter(|(_, origin)| origin.expansion == 0) {
            let text = core.tree.tokens.text(TokenIndex(index as u32), &core.source);
            if !written.source.get(origin.start as usize..).is_some_and(|rest| rest.starts_with(text)) {
                return Err(format!("{:?} does not stand at its origin", String::from_utf8_lossy(text)));
            }
        }
        for diagnostic in &expanded.diagnostics {
            spans_hold(diagnostic, |file| (file == FileId(0)).then_some(written.source.len()))?;
        }
        let homeless = expanded.jumps.iter().any(|jump| jump.target == SyntaxTree::ROOT);
        let quoted = core.tree.kinds.contains(&NodeKind::Quote);
        if homeless && !quoted && expanded.diagnostics.is_empty() && !expanded.incomplete {
            return Err("a jump has neither a target nor a diagnostic".to_owned());
        }
        if !expanded.diagnostics.is_empty() || expanded.incomplete {
            continue;
        }
        let mut core_text = core.source.clone();
        for discarded in (0..core.tree.count()).map(NodeIndex).filter_map(|node| discarded_block(&core.tree, node)) {
            core_text[discarded.end as usize - 1] = b' ';
        }
        let text = declaration_file_text(&core_text);
        if core.tree.kinds.contains(&NodeKind::Form) && !quoted {
            return Err(format!("a form is left: {}", String::from_utf8_lossy(&text)));
        }
        // The core nests deeper than the parser reads, `expand::CORE_NESTING_MAX`.
        let parsed = syntax::parse(&text, FileId(0), "main");
        if !parsed.diagnostics.iter().any(|diagnostic| diagnostic.code == Code::NestingTooDeep) {
            if let Some(error) = error_not_written(&parsed, &written.source) {
                let start = error.primary().map_or(0, |label| label.span.start as usize);
                let rest = String::from_utf8_lossy(&text[start..text.len().min(start + 60)]);
                let text = String::from_utf8_lossy(&text);
                return Err(format!("the core does not parse, {} at {rest:?}: {text}", error.message));
            }
            let read = parsed.slot(SyntaxTree::ROOT, 1).unwrap_or(SyntaxTree::ROOT);
            if let Some(problem) = subtrees_differ((&core.tree, SyntaxTree::ROOT), (&parsed, read)) {
                return Err(format!("{problem}: {}", String::from_utf8_lossy(&text)));
            }
        }
        for seed in 0..RUNS {
            let as_written = body_run(&written, None, &constants, &expansion.uses, user_forms, seed);
            if matches!(as_written.end, Stop::Unsupported(_)) {
                if as_written.end != Stop::Unsupported(NO_BODY) {
                    unread = Some(as_written.end);
                }
                break;
            }
            let in_core = body_run(core, Some(&expanded), &constants, &expansion.uses, user_forms, seed);
            if matches!(as_written.end, Stop::Wrong(_)) {
                if !in_core.calls.starts_with(&as_written.calls) {
                    let text = String::from_utf8_lossy(&text);
                    return Err(format!("seed {seed}: as written {as_written:?}, in core {in_core:?}: {text}"));
                }
                unread = Some(as_written.end);
                break;
            }
            if (&in_core.calls, &in_core.end) != (&as_written.calls, &as_written.end) {
                let text = String::from_utf8_lossy(&text);
                return Err(format!("seed {seed}: as written {as_written:?}, in core {in_core:?}: {text}"));
            }
            runs += 1;
            else_ends += u64::from(as_written.end == Stop::ElseEnds);
            forms.extend(as_written.forms);
        }
    }
    Ok(ExpandCounts { uses, runs, else_ends, forms, unread })
}

/// How often `expand_compare` runs each body, once for each seed from 0: `expand_marks_an_else_that_goes_on` needs an
/// answer of chance 1/5 and one of 2/5 in one run, which seed 18 gives first.
const RUNS: u64 = 24;

/// What `expand_compare` covered: the uses it expanded, the runs it compared, the leading words of the forms those ran,
/// how many of them ended behind an `else` that a path may not leave through, and what ended a body the evaluator does
/// not run or finds wrong, which is compared by its text and its calls up to there alone.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ExpandCounts {
    pub uses: u64,
    pub runs: u64,
    pub else_ends: u64,
    pub forms: BTreeSet<String>,
    pub unread: Option<Stop>,
}

/// The text of a file of one declaration.
fn declaration_file_text(declaration: &[u8]) -> Vec<u8> {
    [b"scope main;\n\n", declaration, b"\n"].concat()
}

/// The first syntax error of a core text that the declaration as written has not. A missing `;` and a malformed literal
/// leave their declaration whole, `SyntaxFault::None`, so it expands and its core has them too.
fn error_not_written<'core>(core: &'core SyntaxTree, written: &[u8]) -> Option<&'core Diagnostic> {
    if !core.has_errors() {
        return None;
    }
    let mended_by = |error: &Diagnostic| error.edits.iter().map(|edit| edit.text.clone()).collect::<Vec<_>>();
    let as_written = syntax::parse(&declaration_file_text(written), FileId(0), "main").diagnostics;
    let is_written =
        |error: &Diagnostic| as_written.iter().any(|own| own.code == error.code && mended_by(own) == mended_by(error));
    core.diagnostics.iter().find(|error| error.severity == Severity::Error && !is_written(error))
}

/// The bytes of a statement that ends in a block and keeps its `;`, which the core tree alone has: the value of what
/// stood there is discarded, and nya writes no `;` behind a block, R-027.
fn discarded_block(tree: &SyntaxTree, node: NodeIndex) -> Option<Range<u32>> {
    let expression = match tree.kind(node) {
        NodeKind::ExpressionStatement => tree.slot(node, 0),
        NodeKind::Defer => tree.slot(node, 1),
        _ => None,
    };
    let is_ended = tree.tokens.kind(tree.last_token(node)) == TokenKind::Semicolon;
    expression.filter(|&it| is_ended && tree.ends_in_block(it)).map(|_| tree.byte_range(node))
}

/// Every label and edit of a diagnostic lies in the text of the file it names, whose length `length` gives.
fn spans_hold(diagnostic: &Diagnostic, length: impl Fn(FileId) -> Option<usize>) -> Result<(), String> {
    let edits = diagnostic.edits.iter().map(|edit| edit.span);
    let holds =
        |span: Span| span.start <= span.end && length(span.file).is_some_and(|length| span.end as usize <= length);
    match diagnostic.labels.iter().map(|label| label.span).chain(edits).all(holds) {
        true => Ok(()),
        false => Err(format!("a place outside the text it names: {diagnostic:?}")),
    }
}

/// The first place where two subtrees differ in a node's kind, its slots or the bytes it covers.
fn subtrees_differ(left: (&SyntaxTree, NodeIndex), right: (&SyntaxTree, NodeIndex)) -> Option<String> {
    let mut pairs = vec![(left.1, right.1)];
    let origins = [left.0.byte_range(left.1).start, right.0.byte_range(right.1).start];
    while let Some((one, other)) = pairs.pop() {
        let (kind, read) = (left.0.kind(one), right.0.kind(other));
        let slots: Vec<_> = left.0.slots(one).collect();
        let slots_read: Vec<_> = right.0.slots(other).collect();
        let same = slots.len() == slots_read.len()
            && slots.iter().zip(&slots_read).all(|(slot, read)| slot.is_some() == read.is_some());
        if kind != read || !same {
            return Some(format!("a {} of the core reads as a {}", kind.name(), read.name()));
        }
        let place = |range: Range<u32>, origin: u32| [range.start.wrapping_sub(origin), range.end.wrapping_sub(origin)];
        let mut range = left.0.byte_range(one);
        if discarded_block(left.0, one).is_some() {
            range.end = left.0.child_last(one).map_or(range.end, |block| left.0.byte_range(block).end);
        }
        let placed = place(range, origins[0]);
        if placed != place(right.0.byte_range(other), origins[1]) {
            return Some(format!("a {} of the core reads at other bytes than {placed:?}", kind.name()));
        }
        pairs.extend(slots.into_iter().flatten().zip(slots_read.into_iter().flatten()));
    }
    None
}

/// The integer constants a file declares, `const LEVEL := 3;`, by name.
fn integer_constants(database: &Database, file: SourceFile) -> BTreeMap<String, i64> {
    let integer = |declaration| {
        let syntax = database.declaration_syntax(declaration)?;
        let name = String::from_utf8_lossy(
            syntax.tree.tokens.text(syntax.tree.main_token(syntax.tree.slot(SyntaxTree::ROOT, 0)?), &syntax.source),
        );
        let value = syntax.tree.slot(SyntaxTree::ROOT, 2).filter(|&it| syntax.tree.kind(it) == NodeKind::Number)?;
        let text = syntax.tree.tokens.text(syntax.tree.main_token(value), &syntax.source);
        Some((name.into_owned(), std::str::from_utf8(text).ok()?.parse().ok()?))
    };
    database.file_summary(file).declarations.iter().filter_map(|&declaration| integer(declaration)).collect()
}
