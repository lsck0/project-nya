//! `requires` clauses, R-082, R-084: what the entries of one ask, read once from the declaration, and the entries that
//! are expressions, checked and evaluated for each instance.
//!
//! 1. `requirements_read` splits a clause at its `and`s and reads each entry. A shape, `T != b1`, `meta.kind(T) is
//!    .pointer` and `is .union` are `TypeRule`s over one parameter; every other entry is evaluated, a shape test under
//!    an `or` or a `not` among them.
//! 2. An evaluated entry is a constant without a name that the declaration holds, of type `b8`, one for each instance,
//!    so it has the checking, the evaluation and the budget every constant has, R-070, R-080. `entry_body` checks it.
//! 3. `clause_diagnostics` checks each evaluated entry once where it is written, with no argument known, and gives the
//!    error of a type without compile time parameters whose entry does not hold, `type_clause_error`.
//! 4. `requirement_missed` asks where a use of a function or a type names an instance, `entry_failure` for the value of
//!    an evaluated entry.

use std::sync::Arc;

use super::generics::{CompileTimeKind, CompileTimeParameter};
use super::names::{Found, PathName, Scope, attachment_unseen, names_type_of_types, path_names, path_texts, path_walk};
use super::shapes::Membership;
use super::{
    Block, BodyChecker, CheckedBody, Db, Expression, FunctionSignature, Signature, SignatureKind, Type, TypeKey, View,
    declaration_kind, scope_name, type_name,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, Instance, ScopeTarget, SourceFile, declaration_file_id,
    declaration_name, name_intern, name_text,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::expand;
use crate::interpret::{self, Cause, EntryAnswer, EntryRefusal, Failure};
use crate::lang::{self, Primitive, Scalar};
use crate::precedence;
use crate::query::Seen;
use crate::syntax::{NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind};
use harness::intern::NameId;

/// The name of an evaluated entry, which no name in the source finds and a message shows.
pub(super) const ENTRY_NAME: &str = "requires";

/// An entry of `requires` with its text for the error that names it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Requirement {
    pub asks: Asks,
    pub text: NameId,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Asks {
    /// A rule over a parameter or a type attached to one, `V` or `V.Lane`.
    OfType { subject: Type, rule: TypeRule },
    /// Any other expression over the parameters, `count > 0`, by the constant it is.
    Evaluated(Declaration),
}

/// What an entry of `requires` asks of one type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeRule {
    /// `meta.kind(T) is .pointer`.
    Pointer,
    /// `meta.kind(T) is .union`.
    Union,
    /// `T: Shape` or `T.Item: Shape`, R-223.
    Shape(Declaration),
    /// `T != b1`, by the scalar.
    Not(Scalar),
}
const _: () = assert!(size_of::<TypeRule>() == 8);
const _: () = assert!(size_of::<Requirement>() == 16);

/// The place of `Self` among a shape's compile time parameters, R-223: after its own, of which it has none before P6.
pub(super) const SELF_PARAMETER: u32 = 0;

/// Why arguments do not meet a clause: the text that stands after the name of what asks, and the author's own help.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Missed {
    pub message: String,
    pub help: Option<String>,
}

impl Missed {
    /// The error at `span` for `named`, a function, an operator or a type.
    pub fn error(self, named: &str, span: Span, label: &str) -> Diagnostic {
        let message = format!("{named} {}", self.message);
        let error = Diagnostic::error(Code::ArgumentsInvalid, message).with_primary(span, label);
        match self.help {
            Some(help) => error.with_help(help),
            None => error,
        }
    }
}

/// The first of the requirements the arguments do not meet, as the file that names the instance and the clause's own
/// file see the attachments, R-222.
pub(super) fn requirement_missed(
    db: Db<'_>,
    files: [SourceFile; 2],
    requirements: &[Requirement],
    arguments: &[Type],
) -> Option<Missed> {
    Membership::new(db, files).requirement_missed(requirements, arguments)
}

/// The first requirement that a type in the generic `signature` misses once `arguments` stand in it, as `Image(T)`
/// does for a `T` that is no texel: the signature itself left it open. `files` are the caller's and the signature's
/// own.
pub(super) fn open_requirement_missed(
    db: Db<'_>,
    files: [SourceFile; 2],
    signature: &FunctionSignature,
    arguments: &[Type],
) -> Option<Missed> {
    // A function without compile time parameters leaves no type open.
    if arguments.is_empty() {
        return None;
    }
    let written = signature.parameters.iter().chain([&signature.result]);
    let open = written.flat_map(|written| written.all_parts(db)).filter(|part| part.is_generic(db));
    open.into_iter().find_map(|part| {
        if let Some(message) = member_missing(db, files, part, arguments) {
            return Some(Missed { message, help: None });
        }
        let (declaration, given) = part.as_declared(db)?;
        let head = queries::type_parameters(db, declaration);
        if head.requirements.is_empty() {
            return None;
        }
        let known = |given: Type| if given.holds_error(db) { Type::ERROR } else { given };
        let given: Vec<Type> = given.types(db).map(|given| known(given.substitute(db, arguments))).collect();
        requirement_missed(db, [files[0], declaration.file(db)], &head.requirements, &given)
    })
}

/// Refuses the type of a constructor's field or variant that asks something of the constructor's parameters,
/// `struct(T: type) { first: T.Item; }` and `struct(T: type) { image: Image(T); }`: only the constructor's instance
/// answers it, and nothing asks there before P5.
pub(super) fn member_type_refuse(db: Db<'_>, written: Type) {
    for part in written.all_parts(db) {
        if matches!(part.key(db), TypeKey::Member { .. }) {
            harness::not_supported("P5");
        }
        let Some((declaration, _)) = part.as_declared(db).filter(|_| part.is_generic(db)) else { continue };
        let requirements = &queries::type_parameters(db, declaration).requirements;
        if requirements.iter().any(|requirement| matches!(requirement.asks, Asks::Evaluated(_))) {
            harness::not_supported("P5");
        }
    }
}

/// The type `T.Item` that the argument for `T` does not attach, or attaches where none of `files` sees it, R-222, in
/// `T.Item.Part` the outermost of the two; `None` for any other type and an argument in error.
pub(super) fn member_missing(db: Db<'_>, files: [SourceFile; 2], written: Type, arguments: &[Type]) -> Option<String> {
    let TypeKey::Member { owner, name } = *written.key(db) else { return None };
    if let Some(message) = member_missing(db, files, owner, arguments) {
        return Some(message);
    }
    let owner = owner.substitute(db, arguments);
    if owner.is_error() {
        return None;
    }
    let (member_name, owner_name) = (name_text(db, name), type_name(db, owner));
    if Type::member(db, owner, name).is_error() {
        return Some(format!("needs a type `{member_name}` that `{owner_name}` does not attach"));
    }
    let unseen = attachment_unseen(db, &files, owner, member_name)?;
    let scope = scope_name(db, unseen.file(db));
    Some(format!("needs the type `{member_name}` of `{owner_name}`, which is not `pub` in `{scope}`"))
}

// ---------------------------------------------------------------------------------------------------- reading a clause

/// The entries of a `requires` of `declaration`, an entry of several shapes, `T: Ordered + Hashable`, as one for each.
pub(super) fn requirements_read(
    db: Db<'_>,
    declaration: Declaration,
    view: &View<'_>,
    requires: NodeIndex,
    parameters: &[CompileTimeParameter],
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Requirement> {
    let scope = Scope::of(db, declaration);
    let run_time = run_time_names(db, scope, view);
    let mut requirements = Vec::new();
    for (ordinal, entry) in clause_entries(view, requires).iter().enumerate() {
        let text = entry_text(db, view, entry);
        let lone = lone_membership(db, view, entry, parameters).map(|test| [test]);
        let entry = lone.as_ref().map_or(entry.as_slice(), |test| test.as_slice());
        match entry_read(db, scope, view, entry, &run_time, diagnostics) {
            EntryRead::Refused => {}
            EntryRead::Rules { subject, rules } => {
                // A clause over a value, `value != 0`.
                let subject =
                    subject_read(db, view, subject, parameters).unwrap_or_else(|| harness::not_supported("P5"));
                let asks = rules.into_iter().map(|rule| Asks::OfType { subject, rule });
                requirements.extend(asks.map(|asks| Requirement { asks, text }));
            }
            EntryRead::Evaluated => {
                // An entry over run time values is checked where they are known, R-240.
                if entry_names_any(view, entry, &run_time) {
                    harness::not_supported("P5");
                }
                let asks = Asks::Evaluated(entry_constant(db, declaration, ordinal));
                requirements.push(Requirement { asks, text });
            }
        }
    }
    requirements
}

/// The test of a function's entry `(T: Shape)` over one of its parameters, which parentheses leave the entry it is
/// without them, R-084. A type evaluates such an entry, since a rule over a shape of its parameter waits for P5.
fn lone_membership(
    db: Db<'_>,
    view: &View<'_>,
    entry: &[NodeIndex],
    parameters: &[CompileTimeParameter],
) -> Option<NodeIndex> {
    let [mut node] = *entry else { return None };
    while view.kind(node) == NodeKind::Paren {
        node = view.slot(node, 0)?;
    }
    if view.kind(node) != NodeKind::Named || view.kind(clause_holder(view)?) != NodeKind::Function {
        return None;
    }
    subject_read(db, view, view.slot(node, 0)?, parameters).map(|_| node)
}

/// The type parameter an entry is about, or a type attached to one, `V.Lane`; `None` for anything else.
fn subject_read(db: Db<'_>, view: &View<'_>, subject: NodeIndex, parameters: &[CompileTimeParameter]) -> Option<Type> {
    let names = path_names(view, subject)?;
    let (parameter, members) = names.split_first()?;
    let index = parameters
        .iter()
        .position(|known| known.kind == CompileTimeKind::Type && name_text(db, known.name) == parameter.text)?;
    let of_parameter = Type::parameter(db, index as u32);
    Some(members.iter().fold(of_parameter, |owner, name| Type::member(db, owner, name_intern(db, name.text))))
}

/// The nodes of each entry of a clause, which `and` joins, R-240: one operand or a run of operands and operators.
fn clause_entries(view: &View<'_>, requires: NodeIndex) -> Vec<Vec<NodeIndex>> {
    let Some(condition) = view.slot(requires, 0) else { return Vec::new() };
    if view.kind(condition) != NodeKind::Chain {
        return vec![vec![condition]];
    }
    let is_and = |&item: &NodeIndex| view.kind(item) == NodeKind::Operator && view.token_text(item) == "and";
    view.children(condition).split(is_and).map(<[NodeIndex]>::to_vec).collect()
}

/// An entry as its author wrote it.
fn entry_text(db: Db<'_>, view: &View<'_>, entry: &[NodeIndex]) -> NameId {
    let (Some(&first), Some(&last)) = (entry.first(), entry.last()) else { return name_intern(db, "") };
    let (start, end) = (view.tree.byte_range(first).start, view.tree.byte_range(last).end);
    let bytes = view.tree.tokens.text_between(start..end, view.source);
    name_intern(db, std::str::from_utf8(bytes).unwrap_or_default().trim())
}

/// The names a clause may read whose values run time gives, R-240: a function's inputs and its named result, a struct's
/// fields and `Self`.
fn run_time_names<'syntax>(db: Db<'_>, scope: Scope, view: &View<'syntax>) -> Vec<&'syntax str> {
    let Some(holder) = clause_holder(view) else { return Vec::new() };
    let named = |list: Option<NodeIndex>| {
        let items = list.map(|list| view.children(list)).unwrap_or_default();
        let items = items.into_iter().filter_map(|item| view.unmarked(item));
        // A `T: type` is known at compile time.
        let is_type =
            move |&item: &NodeIndex| view.slot(item, 1).is_some_and(|kind| names_type_of_types(db, scope, view, kind));
        let at_run_time = items.filter(move |item| !is_type(item));
        let names = at_run_time.filter_map(|item| view.slot(item, 0));
        names.filter(|&name| view.kind(name) == NodeKind::Identifier).map(|name| view.token_text(name))
    };
    if view.kind(holder) != NodeKind::Function {
        return named(view.slot(holder, 2)).chain(["Self"]).collect();
    }
    let result = view.slot(holder, 2).filter(|&result| view.kind(result) == NodeKind::Named);
    let result_name = result.and_then(|result| view.slot(result, 0)).map(|name| view.token_text(name));
    named(view.slot(holder, 1)).chain(result_name).collect()
}

/// Whether an entry names one of `names`, a name after a `.` being a member's.
fn entry_names_any(view: &View<'_>, entry: &[NodeIndex], names: &[&str]) -> bool {
    let (Some(&first), Some(&last)) = (entry.first(), entry.last()) else { return false };
    let tokens = &view.tree.tokens;
    let from = tokens.starts.partition_point(|&start| start < view.tree.byte_range(first).start) as u32;
    let mut follows_dot = false;
    for token in (from..=view.tree.last_token(last).0).map(TokenIndex) {
        let kind = tokens.kind(token);
        if kind.is_trivia() {
            continue;
        }
        let text = std::str::from_utf8(tokens.text(token, view.source)).unwrap_or_default();
        if !follows_dot && kind == TokenKind::Identifier && names.contains(&text) {
            return true;
        }
        follows_dot = kind == TokenKind::Dot;
    }
    false
}

/// What an entry of a clause asks: `Rules` over the type written at `subject`, `T: Shape`, `T != b1`,
/// `meta.kind(T) is .pointer` or `is .union`; `Evaluated`, any other condition, which an instance evaluates; `Refused`,
/// nothing, since a name in it is in error, reported here or where it is declared.
enum EntryRead {
    Rules { subject: NodeIndex, rules: Vec<TypeRule> },
    Evaluated,
    Refused,
}

/// Reads one entry of a clause. `run_time` holds the names that only run time gives a value.
fn entry_read(
    db: Db<'_>,
    scope: Scope,
    view: &View<'_>,
    entry: &[NodeIndex],
    run_time: &[&str],
    diagnostics: &mut Vec<Diagnostic>,
) -> EntryRead {
    match *entry {
        [entry] if view.kind(entry) == NodeKind::Named => {
            let shapes = view.slot(entry, 1).and_then(|shapes| shapes_read(db, scope, view, shapes, diagnostics));
            // A shape over arguments, `Sized(4)`.
            let Some((subject, shapes)) = view.slot(entry, 0).zip(shapes) else { harness::not_supported("P6") };
            if shapes.is_empty() {
                return EntryRead::Refused;
            }
            EntryRead::Rules { subject, rules: shapes }
        }
        [subject, operator, scalar] if view.token_text(operator) == "!=" => {
            let Some(scalar) = Scalar::from_name(view.text(scalar)) else { return EntryRead::Evaluated };
            EntryRead::Rules { subject, rules: vec![TypeRule::Not(scalar)] }
        }
        [kind, is, wanted] if view.token_text(is) == "is" => {
            let callee = view.slot(kind, 0).filter(|_| view.kind(kind) == NodeKind::Call);
            let names = callee.and_then(|callee| path_names(view, callee)).unwrap_or_default();
            let is_of_meta = is_kind_of_meta(db, scope, &names);
            if !is_of_meta
                && !names.is_empty()
                && !entry_names_any(view, entry, run_time)
                && let Some(error) = callee_missing(db, scope, &names)
            {
                diagnostics.push(error);
                return EntryRead::Refused;
            }
            let arguments = if is_of_meta {
                view.slot(kind, 1).map(|list| view.children(list))
            } else {
                primitive_arguments(db, scope, view, kind, Primitive::Kind)
            };
            // Any other test with `is` is of a value the entry computes.
            let Some([subject]) = arguments.as_deref() else { harness::not_supported("P6") };
            let rule = match view.enum_name(wanted) {
                Some("pointer") => TypeRule::Pointer,
                Some("union") => TypeRule::Union,
                _ => harness::not_supported("P6"),
            };
            EntryRead::Rules { subject: *subject, rules: vec![rule] }
        }
        _ => EntryRead::Evaluated,
    }
}

/// The shapes after an entry's `:`, one or several joined by `+`, a name that is none reported and left out; `None` for
/// what is no name, `Sized(4)`.
fn shapes_read(
    db: Db<'_>,
    scope: Scope,
    view: &View<'_>,
    shapes: NodeIndex,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Vec<TypeRule>> {
    let items = if view.kind(shapes) == NodeKind::Chain { view.children(shapes) } else { vec![shapes] };
    let mut rules = Vec::new();
    for shape in items.split(|&item| view.kind(item) == NodeKind::Operator && view.token_text(item) == "+") {
        let [shape] = *shape else { return None };
        rules.extend(shape_find(db, scope, &path_names(view, shape)?, diagnostics).map(TypeRule::Shape));
    }
    Some(rules)
}

/// The struct a shape's name or path means; `None` for one in error, reported here unless its error stands elsewhere.
fn shape_find(
    db: Db<'_>,
    scope: Scope,
    names: &[PathName<'_>],
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Declaration> {
    let walk = path_walk(db, scope, &path_texts(names));
    let PathName { text: name, span } = names[walk.steps.len().saturating_sub(1)];
    let is_whole = walk.steps.len() == names.len();
    if let Some(error) = walk.found.missing(db, if is_whole { "shape" } else { "scope" }, name, span) {
        diagnostics.push(error);
        return None;
    }
    if walk.found == (Found::Nothing { silent: true }) {
        return None;
    }
    let shape = walk.found.declaration().filter(|&shape| is_whole && is_declared_as(db, shape, NodeKind::Struct));
    if shape.is_none() {
        let error = Diagnostic::error(Code::KindWrong, format!("`{name}` is no shape"));
        diagnostics.push(error.with_primary(span, "a struct goes here"));
    }
    shape
}

/// Whether a declaration's value is a struct, a union or an enum, whichever `form` is, by its syntax: its signature may
/// wait on the one that asks.
pub(super) fn is_declared_as(db: Db<'_>, declaration: Declaration, form: NodeKind) -> bool {
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return false };
    let view = View::new(&syntax);
    let value = view.declaration().and_then(|node| view.slot(node, 2));
    value.is_some_and(|value| view.kind(value) == form)
}

// --------------------------------------------------------------------------------------------------- evaluated entries

/// The constant an entry is, by its place in the clause of the declaration that holds it.
fn entry_constant(db: Db<'_>, holder: Declaration, ordinal: usize) -> Declaration {
    Declaration::new(db, holder.file(db), Some(holder), name_intern(db, ENTRY_NAME), 0, ordinal as u32)
}

/// The arguments of a call of `primitive`, by whatever name the file has for it; `None` for any other node.
fn primitive_arguments(
    db: Db<'_>,
    scope: Scope,
    view: &View<'_>,
    call: NodeIndex,
    primitive: Primitive,
) -> Option<Vec<NodeIndex>> {
    if view.kind(call) != NodeKind::Call {
        return None;
    }
    let callee = path_find(db, scope, view, view.slot(call, 0)?)?;
    let is_called = queries::declaration_signature(db, callee).kind == SignatureKind::Primitive(primitive);
    is_called.then(|| view.slot(call, 1).map(|list| view.children(list)).unwrap_or_default())
}

/// Whether a path is `kind` of a name for `std/meta`, by the import alone: most programs ask nothing else of `kind`, and
/// one that looks it up reads its signature and `meta.Kind` with it. `std/meta` declares one `kind`, the primitive.
fn is_kind_of_meta(db: Db<'_>, scope: Scope, names: &[PathName<'_>]) -> bool {
    let [object, member] = names else { return false };
    if member.text != "kind" {
        return false;
    }
    let bound = path_walk(db, scope, &[object.text]).found.scope(db).flatten();
    matches!(bound, Some(ScopeTarget::File(file)) if super::is_meta(db, file))
}

/// The error of a called function's path that names nothing.
fn callee_missing(db: Db<'_>, scope: Scope, names: &[PathName<'_>]) -> Option<Diagnostic> {
    let walk = path_walk(db, scope, &path_texts(names));
    let PathName { text: name, span } = names[walk.steps.len().saturating_sub(1)];
    let what = if walk.steps.len() == names.len() { "function" } else { "scope" };
    walk.found.missing(db, what, name, span)
}

/// The declaration a path names, `None` for one that ends early or finds none.
fn path_find(db: Db<'_>, scope: Scope, view: &View<'_>, path: NodeIndex) -> Option<Declaration> {
    let names = path_names(view, path)?;
    let walk = path_walk(db, scope, &path_texts(&names));
    walk.found.declaration().filter(|_| walk.steps.len() == names.len())
}

/// What the clause of a declaration stands on: its function, struct or union. The clause of a function without a body,
/// which stands on its type, waits for P5, as `function_read` says.
fn clause_holder(view: &View<'_>) -> Option<NodeIndex> {
    let node = view.declaration()?;
    let holder = view.slot(node, 2)?;
    matches!(view.kind(holder), NodeKind::Function | NodeKind::Struct | NodeKind::Union).then_some(holder)
}

fn clause_node(view: &View<'_>) -> Option<NodeIndex> {
    // The copy of a scope line's clause is the clause alone.
    if view.kind(SyntaxTree::ROOT) == NodeKind::Requires {
        return Some(SyntaxTree::ROOT);
    }
    view.slot(clause_holder(view)?, 3)
}

/// The nodes of a function's copy that the evaluated entries of its clause are.
pub(super) fn evaluated_nodes(db: Db<'_>, function: Declaration, view: &View<'_>) -> Vec<NodeIndex> {
    let Ok(signature) = queries::signature_kept(db, function) else {
        return Vec::new();
    };
    let entries = clause_node(view).map(|clause| clause_entries(view, clause)).unwrap_or_default();
    let evaluated = signature.requirements.iter().filter_map(|requirement| match requirement.asks {
        Asks::Evaluated(constant) => entries.get(constant.ordinal(db) as usize),
        Asks::OfType { .. } => None,
    });
    evaluated.flatten().copied().collect()
}

/// The checked body of an evaluated entry for one instance, whose value is the entry's; refused once an edit removed
/// the entry.
pub(super) fn entry_body(db: Db<'_>, instance: Instance, seen: Seen<'_>) -> CheckedBody {
    let constant = instance.declaration(db);
    let holder = constant.owner(db).expect("an entry has the declaration its clause stands on");
    let Some(expanded) = expand::expanded_build(db, holder) else { return CheckedBody::refused(Vec::new()) };
    // They are the holder's own, which its file reports.
    if expanded.is_cut || !expanded.diagnostics.is_empty() {
        return CheckedBody::refused(expanded.diagnostics);
    }
    let view = View::core(&expanded);
    let entries = clause_node(&view).map(|clause| clause_entries(&view, clause)).unwrap_or_default();
    let Some(entry) = entries.get(constant.ordinal(db) as usize) else {
        return CheckedBody::refused(Vec::new());
    };

    let folded = precedence::copy_chains_fold(db, &expanded.syntax);
    let boolean = Type::scalar(Scalar::B8);
    let mut checker = BodyChecker::new(db, instance, Scope::of(db, holder), view, &folded, boolean, seen);
    checker.in_constant = true;
    checker.parameters.clone_from(&queries::declaration_signature(db, holder).parameters);
    checker.arguments.clone_from(instance.arguments(db));
    let value = checker.entry_check(entry);
    // A body names the phase it waits for in the program's own report, and an entry has none.
    if let Some(phase) = checker.body.waits_for {
        harness::not_supported(phase);
    }

    let statements = [checker.body.statements.len() as u32; 2];
    checker.body.blocks.push(Block { statements, value: Some(value) });
    checker.body
}

impl BodyChecker<'_> {
    /// The type that the clause around states for the constant `name` of the type parameter `object`, whose argument is
    /// `member`, by a shape the parameter must meet; `None` where no clause states one.
    pub(super) fn constant_type_stated(&self, object: NodeIndex, member: Type, name: &str) -> Option<Type> {
        let mut around = Some(self.holder.declaration(self.db));
        while let Some(declaration) = around {
            around = declaration.owner(self.db);
            if super::is_held_constant(self.db, declaration) {
                continue;
            }
            let signature = queries::declaration_signature(self.db, declaration);
            let Some(parameter) = subject_read(self.db, &self.view, object, &signature.parameters) else { continue };
            return signature.requirements.iter().find_map(|requirement| {
                let Asks::OfType { subject, rule: TypeRule::Shape(shape) } = requirement.asks else { return None };
                if subject != parameter {
                    return None;
                }
                let constants = queries::shape_constant_types(self.db, shape);
                let found = constants.binary_search_by_key(&name, |constant| name_text(self.db, constant.name)).ok()?;
                Some(constants[found].stated.substitute(self.db, &[member]))
            });
        }
        None
    }

    fn entry_check(&mut self, entry: &[NodeIndex]) -> u32 {
        let boolean = Some(Type::scalar(Scalar::B8));
        let [first, ..] = *entry else { return self.error_expression() };
        if entry.len() > 1 {
            return match self.folded.entry_root(first) {
                Some(root) => self.fold_check(root, boolean),
                // The fold's own diagnostic says why, R-380.
                None => self.error_expression(),
            };
        }
        let Some(arguments) = primitive_arguments(self.db, self.scope, &self.view, first, Primitive::Require) else {
            return self.expression_check(first, boolean);
        };
        match *arguments {
            [condition, _help] => self.expression_check(condition, boolean),
            // The edit is a `meta.Edit`, which quotes give.
            [_, _, _edit] => harness::not_supported("P7"),
            _ => {
                let message = format!("`meta.require` takes a condition and its help, given {}", arguments.len());
                self.error(Code::ArgumentsInvalid, message, self.view.span(first), "called here");
                self.error_expression()
            }
        }
    }

    /// A membership test `T: Shape` that is a part of an entry, `(T: Numeric or T == b8)` and `not T: Shape`, a boolean
    /// known where the instance is, R-084.
    pub(super) fn membership_check(&mut self, test: NodeIndex) -> u32 {
        let boolean = Type::scalar(Scalar::B8);
        let mut mistakes = Vec::new();
        let shapes = self.view.slot(test, 1);
        let shapes = shapes.and_then(|shapes| shapes_read(self.db, self.scope, &self.view, shapes, &mut mistakes));
        // A shape over arguments, `Sized(4)`.
        let Some(shapes) = shapes else { harness::not_supported("P6") };
        let is_mistaken = !mistakes.is_empty();
        self.body.diagnostics.append(&mut mistakes);
        let member = self.view.slot(test, 0).map_or(Type::ERROR, |member| self.type_read(member));
        if is_mistaken || member.is_error() {
            return self.value_unknown(boolean);
        }
        let holds = Membership::is_met(self.db, self.scope.file, member, &shapes);
        self.push(Expression::Boolean(holds), boolean)
    }
}

/// Whether a declaration is the `requires` of a scope line: the reserved word names no other one of a file's scope.
pub(super) fn is_scope_clause(db: Db<'_>, declaration: Declaration) -> bool {
    declaration.owner(db).is_none() && declaration_name(db, declaration) == ENTRY_NAME
}

/// Records what the evaluated entries of a scope line's clause name.
pub(super) fn scope_clause_read(db: Db<'_>, signature: &Signature, seen: Seen<'_>) {
    for requirement in &signature.requirements {
        if let Asks::Evaluated(constant) = requirement.asks {
            entry_body(db, Instance::of(db, constant), seen);
        }
    }
}

/// The body of an evaluated entry where it is written, each argument the error type, so what is wrong in it is wrong
/// for every instance, R-084.
fn definition_body(db: Db<'_>, constant: Declaration) -> Arc<CheckedBody> {
    let holder = constant.owner(db).expect("an entry has the declaration its clause stands on");
    let count = queries::declaration_signature(db, holder).parameters.len();
    queries::body_check(db, Instance::new(db, constant, vec![Type::ERROR; count]))
}

/// The errors of a declaration's clause that no argument changes, a name nothing declares or an entry that is no `b8`,
/// each once and in its copy; what depends on an argument is the error of the call or the type that gives it.
pub(crate) fn clause_diagnostics(db: Db<'_>, signature: &Signature) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for requirement in &signature.requirements {
        let Asks::Evaluated(constant) = requirement.asks else { continue };
        for diagnostic in &definition_body(db, constant).diagnostics {
            if !diagnostics.contains(diagnostic) {
                diagnostics.push(diagnostic.clone());
            }
        }
    }
    diagnostics.extend(type_clause_error(db, signature));
    diagnostics
}

/// The error of the first entry that does not hold on a type without compile time parameters, at the entry: the type is
/// its own one instance, so its declaration is where the clause is checked, R-240. Asked beside the signatures, never
/// within one, since an entry may ask for the attachments of the type itself.
fn type_clause_error(db: Db<'_>, signature: &Signature) -> Option<Diagnostic> {
    if !signature.parameters.is_empty() || signature.function().is_some() {
        return None;
    }
    signature.requirements.iter().find_map(|requirement| {
        let Asks::Evaluated(constant) = requirement.asks else { return None };
        let holder = constant.owner(db)?;
        let files = [holder.file(db); 2];
        // An import that sets the parameters of a scope line is where its clause is checked under them.
        if holder.file(db).is_instance() {
            return None;
        }
        let missed = requirement_missed(db, files, std::slice::from_ref(requirement), &[])?;
        let span = Span { file: FileId(0), ..entry_span(db, holder, requirement)? };
        let named = match declaration_kind(db, holder) {
            Some(DeclarationKind::Clause) => scope_name(db, holder.file(db)),
            _ => declaration_name(db, holder).to_owned(),
        };
        Some(missed.error(&format!("`{named}`"), span, ENTRY_SPAN_LABEL))
    })
}

pub(super) const ENTRY_SPAN_LABEL: &str = "required here";

/// Where an evaluated entry of the clause of `holder` stands, in the holder's copy.
pub(super) fn entry_span(db: Db<'_>, holder: Declaration, requirement: &Requirement) -> Option<Span> {
    let Asks::Evaluated(constant) = requirement.asks else { return None };
    let syntax = queries::declaration_syntax(db, holder)?;
    let view = View::new(&syntax);
    let entries = clause_entries(&view, clause_node(&view)?);
    let entry = entries.get(constant.ordinal(db) as usize)?;
    let end = view.span(*entry.last()?).end;
    Some(Span { file: declaration_file_id(holder), end, ..view.span(*entry.first()?) })
}

/// Whether an evaluated entry names one of the compile time parameters whose argument is in error.
fn entry_names_error(db: Db<'_>, constant: Declaration, arguments: &[Type]) -> bool {
    let holder = constant.owner(db).expect("an entry has the declaration its clause stands on");
    let parameters = &queries::declaration_signature(db, holder).parameters;
    let in_error = parameters.iter().zip(arguments).filter(|(_, argument)| argument.is_error());
    let names: Vec<&str> = in_error.map(|(parameter, _)| name_text(db, parameter.name)).collect();
    let Some(syntax) = queries::declaration_syntax(db, holder) else { return true };
    let view = View::new(&syntax);
    let entries = clause_node(&view).map(|clause| clause_entries(&view, clause)).unwrap_or_default();
    entries.get(constant.ordinal(db) as usize).is_none_or(|entry| entry_names_any(&view, entry, &names))
}

/// Why an evaluated entry does not hold for the arguments; `None` for one that does, for one that names an argument in
/// error or not known yet, and for an entry whose error stands elsewhere, where it is written or at a declaration it names, R-380.
pub(super) fn entry_failure(db: Db<'_>, constant: Declaration, arguments: &[Type]) -> Option<String> {
    if arguments.iter().any(|argument| argument.is_generic(db))
        || arguments.iter().any(|argument| argument.is_error()) && entry_names_error(db, constant, arguments)
    {
        return None;
    }
    let instance = Instance::new(db, constant, arguments.to_vec());
    let evaluating = match interpret::entry_begin(db, instance) {
        EntryAnswer::Evaluated(evaluating) => evaluating,
        EntryAnswer::Refused(refusal) => return Some(refusal.reason()),
        EntryAnswer::Foreseen => return None,
    };
    let evaluated = entry_evaluate(db, instance);
    let refused = interpret::entry_end(db, evaluating, evaluated.refusal);
    refused.map(EntryRefusal::reason).or(evaluated.failure)
}

/// What the queries of an entry gave: why it does not hold, and why one that it needs has no answer.
#[derive(Default)]
struct EvaluatedEntry {
    failure: Option<String>,
    refusal: Option<EntryRefusal>,
}

fn entry_evaluate(db: Db<'_>, entry: Instance) -> EvaluatedEntry {
    let failed = |failure: Option<String>| EvaluatedEntry { failure, refusal: None };
    let refused = |body: Instance| {
        let refusal = queries::body_check(db, body).refused_entry?;
        Some(EvaluatedEntry { failure: None, refusal: Some(refusal) })
    };
    let body = queries::body_check(db, entry);
    if !body.is_clean() {
        // An error that `clause_diagnostics` gives.
        if !definition_body(db, entry.declaration(db)).diagnostics.is_empty() {
            return EvaluatedEntry::default();
        }
        if body.is_cyclic {
            return failed(Some(EntryRefusal::Circular.reason()));
        }
        let failure = || body.diagnostics.first().map(|found| entry_failure_of("is in error", &found.message));
        return refused(entry).unwrap_or_else(|| failed(failure()));
    }
    match &queries::constant_value(db, entry).outcome {
        Ok(value) if value.bytes().first() == Some(&1) => EvaluatedEntry::default(),
        Ok(_) => failed(Some(", which is false here".to_owned())),
        Err(failure) => {
            let broken = if let Cause::Broken(broken) = failure.cause { refused(broken) } else { None };
            let text = || failure_text(db, failure).map(|text| entry_failure_of("has no value", &text));
            broken.unwrap_or_else(|| failed(text()))
        }
    }
}

/// How many times a failure says that something is in error for a reason that says the same again.
const REASONS_SHOWN_MAX: usize = 3;

/// An entry's failure for a reason of its own, for the last one alone at the end of a long row of entries.
fn entry_failure_of(state: &str, reason: &str) -> String {
    const IN_ERROR: &str = "is in error: ";
    let is_long = reason.matches(IN_ERROR).count() > REASONS_SHOWN_MAX;
    let last = reason.rsplit_once(IN_ERROR).filter(|_| is_long).map_or(reason, |(_, last)| last);
    format!(", which {state}: {last}")
}

/// Why an entry has no value; `None` where a declaration in error is the cause and has the report.
fn failure_text(db: Db<'_>, failure: &Failure) -> Option<String> {
    let text = match failure.cause {
        Cause::Broken(broken) => return broken_text(db, broken),
        Cause::Trap(kind) => format!("it traps with `{}`", kind.name()),
        Cause::Exceeded(_) => "it passes what one evaluation may take".to_owned(),
        // Only run time gives its value, so it is checked there, R-240.
        Cause::Unreachable(_) | Cause::Address => harness::not_supported("P5"),
        Cause::NeedsItself => "it needs itself".to_owned(),
        Cause::Awaits(phase) => harness::not_supported(phase),
        Cause::Dangling(_) | Cause::Writable(_) | Cause::Unevaluated(_) | Cause::Unwritten(_) => {
            panic!("an entry's value is a boolean, evaluated with the constants it reads")
        }
    };
    Some(text)
}

/// The error of a function or constant that an entry needs, for the entry's own error to carry; `None` where the file
/// that declares it reports it, R-380. No file reports an instance or a declaration of an outlined file that only a
/// clause reaches, since `program_instances` walks what bodies name.
fn broken_text(db: Db<'_>, broken: Instance) -> Option<String> {
    let declaration = broken.declaration(db);
    if broken.arguments(db).is_empty() && !queries::is_outlined(db, declaration.file(db)) {
        return None;
    }
    let name = declaration_name(db, declaration);
    let body = queries::body_check(db, broken);
    if body.is_cyclic {
        return Some(format!("`{name}` is in error: it needs itself"));
    }
    let reason = &body.diagnostics.first()?.message;
    Some(format!("`{name}` is in error: {reason}"))
}

/// The help of an entry `meta.require(condition, help)`, R-082, a literal or a constant's name.
pub(super) fn entry_help(db: Db<'_>, constant: Declaration) -> Option<String> {
    let holder = constant.owner(db)?;
    let syntax = queries::declaration_syntax(db, holder)?;
    let view = View::new(&syntax);
    let entries = clause_entries(&view, clause_node(&view)?);
    let [call] = *entries.get(constant.ordinal(db) as usize)?.as_slice() else { return None };
    let scope = Scope::of(db, holder);
    let help = primitive_arguments(db, scope, &view, call, Primitive::Require)?.get(1).copied()?;
    if view.kind(help) == NodeKind::String {
        let bytes = lang::string_decode(view.token_bytes(help)).ok()?;
        return Some(String::from_utf8_lossy(&bytes).into_owned());
    }
    match &queries::declaration_signature(db, path_find(db, scope, &view, help)?).kind {
        SignatureKind::Text { bytes, .. } => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}
