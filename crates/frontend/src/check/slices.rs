//! A list where a slice is wanted, `f(.{ 1, 2 })`, R-280: its elements are a constant without a name, in read-only
//! memory as every constant is, R-070, and the slice points at them. `slice_list_check` checks one:
//!
//! 1. `constant_open` sets the body being checked aside for the constant's own.
//! 2. `elements_check` checks the elements into it, in which a local of the enclosing body has no value.
//! 3. `constant_close` takes the finished body and goes on with the enclosing one.
//! 4. `constant_slice_push` adds the slice of the constant to the enclosing body.
//!
//! The constant is a declaration its holder owns, the function or constant whose body the list stands in: that body
//! keeps the constant's body in `CheckedBody::list_constants`, and every query about the constant reads it there.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::literals::Item;
use super::{Block, BodyChecker, CheckedBody, Db, Expression, Type, control, sizes_checked};
use crate::database::{self as queries, Declaration, Instance, declaration_name, name_intern};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::lang::Scalar;
use crate::precedence::Folded;
use crate::syntax::{NodeIndex, NodeKind};

/// The name of a list's constant, which no name in the source finds and a message shows.
const LIST_CONSTANT_NAME: &str = ".{ ... }";

pub(crate) fn is_list_constant(db: Db<'_>, declaration: Declaration) -> bool {
    declaration.owner(db).is_some() && declaration_name(db, declaration) == LIST_CONSTANT_NAME
}

/// The constant of the list at `index` among those of its holder's body.
fn list_constant(db: Db<'_>, holder: Instance, index: usize) -> Instance {
    let owner = holder.declaration(db);
    let name = name_intern(db, LIST_CONSTANT_NAME);
    let declaration = Declaration::new(db, owner.file(db), Some(owner), name, 0, index as u32);
    Instance::new(db, declaration, holder.arguments(db).clone())
}

/// The body of a list's constant, which its holder's body keeps; refused once an edit removed the list.
pub(super) fn list_constant_body(db: Db<'_>, constant: Instance) -> CheckedBody {
    let declaration = constant.declaration(db);
    let owner = declaration.owner(db).expect("a list's constant has a holder");
    let holder = queries::body_check(db, Instance::new(db, owner, constant.arguments(db).clone()));
    match holder.list_constants.get(declaration.ordinal(db) as usize) {
        Some(body) => CheckedBody::clone(body),
        None => CheckedBody::refused(Vec::new()),
    }
}

/// What the checker keeps of the enclosing body while it checks a list's constant.
struct EnclosingBody {
    holder: Instance,
    body: CheckedBody,
    callee_indices: BTreeMap<u32, u32>,
    named_sites: Vec<(u32, u32)>,
    enclosing_names: usize,
    enclosing_reads: Vec<Span>,
    in_constant: bool,
    path_ended: bool,
    joins: Vec<control::Join>,
    open_targets: Vec<control::OpenTarget>,
    deferred_from: Option<usize>,
    unreached: Vec<u32>,
    rows_extra: control::RowCount,
}

/// The parts of a wanted `Slice(P)`.
struct SliceWanted {
    slice: Type,
    element: Type,
    writes: bool,
}

impl BodyChecker<'_> {
    /// The list `literal` as a value of the slice type `slice`.
    pub(super) fn slice_list_check(&mut self, literal: NodeIndex, items: &[Item], slice: Type) -> u32 {
        let Some(wanted) = self.slice_wanted(slice) else { return self.error_expression() };
        let storage = Type::storage(self.db, wanted.element, Type::value(self.db, items.len() as u64));

        let constant = list_constant(self.db, self.holder, self.body.list_constants.len());
        let enclosing = self.constant_open(constant);
        let elements = self.elements_check(literal, items, storage, slice);
        let enclosing_reads = std::mem::take(&mut self.enclosing_reads);
        let mut constant_body = self.constant_close(enclosing, elements, storage);

        let has_errors = !constant_body.is_clean();
        self.body.diagnostics.append(&mut constant_body.diagnostics);
        self.body.waits_for = self.body.waits_for.or(constant_body.waits_for);
        if let Some(&read) = enclosing_reads.first() {
            self.run_time_element_error(literal, items, &wanted, read);
            return self.error_expression();
        }
        if wanted.writes {
            self.constant_written_error(literal, items, &wanted);
            return self.error_expression();
        }
        if has_errors {
            return self.error_expression();
        }
        self.body.list_constants.push(Arc::new(constant_body));
        self.constant_slice_push(literal, constant, storage, &wanted, items.len())
    }

    fn slice_wanted(&self, slice: Type) -> Option<SliceWanted> {
        let (_, arguments) = slice.as_declared(self.db)?;
        let pointer = arguments.types(self.db).next()?;
        let (element, writes) = pointer.pointee(self.db)?;
        Some(SliceWanted { slice, element, writes })
    }

    fn constant_open(&mut self, constant: Instance) -> EnclosingBody {
        EnclosingBody {
            holder: std::mem::replace(&mut self.holder, constant),
            body: std::mem::take(&mut self.body),
            callee_indices: std::mem::take(&mut self.callee_indices),
            named_sites: std::mem::take(&mut self.named_sites),
            enclosing_names: std::mem::replace(&mut self.enclosing_names, self.names.len()),
            enclosing_reads: std::mem::take(&mut self.enclosing_reads),
            in_constant: std::mem::replace(&mut self.in_constant, true),
            path_ended: std::mem::replace(&mut self.path_ended, false),
            joins: std::mem::take(&mut self.joins),
            open_targets: std::mem::take(&mut self.open_targets),
            deferred_from: self.deferred_from.take(),
            unreached: std::mem::take(&mut self.unreached),
            rows_extra: std::mem::take(&mut self.rows_extra),
        }
    }

    /// The constant's finished body, whose value is `elements`, `None` for a list in error.
    fn constant_close(&mut self, enclosing: EnclosingBody, elements: Option<u32>, storage: Type) -> CheckedBody {
        let value = elements.unwrap_or_else(|| self.error_expression());
        // The rows of the elements stand in the constant and not where the enclosing body writes them.
        self.rows_extra = enclosing.rows_extra.with(self.rows_extra, 1).with(self.body.rows_held(), -1);
        self.unreached = enclosing.unreached;
        let statements = [self.body.statements.len() as u32; 2];
        self.body.blocks.push(Block { statements, value: Some(value) });
        let constant_body = std::mem::replace(&mut self.body, enclosing.body);
        self.holder = enclosing.holder;
        self.callee_indices = enclosing.callee_indices;
        self.named_sites = enclosing.named_sites;
        self.enclosing_names = enclosing.enclosing_names;
        self.enclosing_reads = enclosing.enclosing_reads;
        self.in_constant = enclosing.in_constant;
        self.path_ended = enclosing.path_ended;
        self.joins = enclosing.joins;
        self.open_targets = enclosing.open_targets;
        self.deferred_from = enclosing.deferred_from;
        sizes_checked(self.db, self.holder.declaration(self.db), storage, constant_body)
    }

    /// The slice whose `start` points at the constant's first element and whose `count` is that of the list.
    fn constant_slice_push(
        &mut self,
        literal: NodeIndex,
        constant: Instance,
        storage: Type,
        wanted: &SliceWanted,
        count: usize,
    ) -> u32 {
        let site = self.view.start(literal);
        let count_type = Type::scalar(Scalar::U64);
        let callee = self.callee_index(constant);
        let place = self.named_place(callee, storage, site);
        let pointer = self.push_at(Expression::Address(place), storage.pointer_to(self.db, false), site);
        let index = self.literal_push(0, count_type);
        let start = self.push(Expression::Element { pointer, index }, wanted.element.pointer_to(self.db, false));
        let count = self.literal_push(count as u128, count_type);
        self.struct_push(vec![0, start, 1, count], wanted.slice)
    }

    fn run_time_element_error(&mut self, literal: NodeIndex, items: &[Item], wanted: &SliceWanted, read: Span) {
        let message = format!(
            "a list where `{}` is wanted is a constant in read-only memory, and this one holds a value of run time",
            self.name(wanted.slice)
        );
        let error = Diagnostic::error(Code::TypeMismatch, message)
            .with_primary(self.view.span(literal), "no constant")
            .with_secondary(read, "known at run time only")
            .with_help(self.local_array_help(items, wanted));
        self.body.diagnostics.push(error);
    }

    fn constant_written_error(&mut self, literal: NodeIndex, items: &[Item], wanted: &SliceWanted) {
        let message = format!(
            "a list where `{}` is wanted is a constant in read-only memory, which nothing writes",
            self.name(wanted.slice)
        );
        let error = Diagnostic::error(Code::TypeMismatch, message)
            .with_primary(self.view.span(literal), "read-only")
            .with_help(self.local_array_help(items, wanted));
        self.body.diagnostics.push(error);
    }

    /// What to write in place of a list that is no constant: the slice of one local, or of a local array.
    fn local_array_help(&self, items: &[Item], wanted: &SliceWanted) -> String {
        if let [only] = items
            && let Folded::Syntax(node) = only.value.get()
            && matches!(self.view.kind(node), NodeKind::Identifier | NodeKind::Member)
        {
            let reference = if wanted.writes { "&mut " } else { "&" };
            return format!("write `slice.of_one({reference}{})`", self.view.text(node));
        }
        let mutable = if wanted.writes { "mut " } else { "" };
        let element = self.name(wanted.element);
        let count = items.len();
        format!("declare an array, `let {mutable}values: {element}[{count}] = .{{ ... }};`, and write `values[..]`")
    }
}
