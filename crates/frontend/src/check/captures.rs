//! The capture list of a block, `[items, mut total] { ... }`, R-066: a block's names go in, and inside it only the
//! locals its list names are seen, each to be read unless it is marked `mut`. The steps, in order:
//!
//! 1. `capture_list_read` finds the local each name of the list means and reports the names that capture none.
//! 2. `outer_names_hide` hides the locals around the block and binds the captured ones again.
//! 3. `control_check` checks the block as any other, its value and the jumps in it the enclosing function's.
//! 4. `outer_names_show` gives the names around the block back.
//!
//! A hidden local is still found, so that its use says what is wrong: `local_uncaptured_report`.
//!
//! A function literal's list, `fn[threshold, mut total](item: u32) { ... }`, R-053, means the same locals. The literal
//! is a function of its own, so they reach it in an environment, a struct of what it captures. The steps, in order:
//!
//! 1. `captured_types` gives the types of the locals the list names, the arguments of the literal's instance.
//! 2. `environment_make` builds the environment where the literal stands, a copy of each local or a pointer to it.
//! 3. In the literal's own body `captures_bind` binds the names, and `captured_place` is what one of them means.

use super::control::Wanted;
use super::generics::{CompileTimeKind, captured_fields};
use super::names::{Binding, Bound};
use super::uses::row_count;
use super::{BodyChecker, Expression, Local, Place, Type};
use crate::database::name_text;
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::syntax::{NodeIndex, NodeKind};

/// The local of a literal with captures that holds the pointer to its environment.
const ENVIRONMENT_LOCAL: u32 = 0;

/// A name of a capture list.
#[derive(Clone, Copy)]
struct Capture {
    name: NodeIndex,
    writes: bool,
}
const _: () = assert!(size_of::<Capture>() == 8);

/// The names a capture block hides: those that `mark` wrote, R-271, among the first `name_count` of the names in scope.
/// A block a template wrote hides none of the user's.
#[derive(Clone, Copy)]
pub(super) struct HiddenNames {
    mark: u32,
    name_count: usize,
}

impl<'checker> BodyChecker<'checker> {
    pub(super) fn capture_block_check(&mut self, node: NodeIndex, wanted: Wanted) -> u32 {
        let Some(block) = self.view.slot(node, 1).filter(|&block| self.view.kind(block) == NodeKind::Block) else {
            return self.error_expression();
        };
        let captured = self.capture_list_read(node);
        self.outer_names_hide(node, captured);
        let checked = self.control_check(block, wanted);
        self.outer_names_show();
        checked
    }

    /// The names a capture list writes.
    fn captures_of(&self, node: NodeIndex) -> Vec<Capture> {
        let written = self.view.slot(node, 0).map(|list| self.view.children(list)).unwrap_or_default();
        let capture = |written: NodeIndex| {
            let writes = self.view.kind(written) == NodeKind::Mut;
            let name = if writes { self.view.slot(written, 0)? } else { written };
            (self.view.kind(name) == NodeKind::Identifier).then_some(Capture { name, writes })
        };
        written.into_iter().filter_map(capture).collect()
    }

    /// The names a block's list captures, each with what it is bound to.
    fn capture_list_read(&mut self, node: NodeIndex) -> Vec<Bound<'checker>> {
        let captures = self.captures_of(node);
        let mut captured: Vec<Bound<'checker>> = Vec::with_capacity(captures.len());
        for capture in captures {
            let (text, mark) = (self.view.token_text(capture.name), self.view.mark(capture.name));
            let span = self.view.token_span(capture.name);
            if captured.iter().any(|other| other.is_named(text, mark)) {
                let message = format!("`{text}` stands twice in one capture list");
                self.error(Code::NameTaken, message, span, "captured again here");
                continue;
            }
            captured.push(match self.captured_local(capture) {
                Ok(local) => {
                    if let Binding::Enclosing = local.binding {
                        self.enclosing_reads.push(span);
                    }
                    Bound { is_read_only: !capture.writes, ..local }
                }
                Err(error) => {
                    // What the block does with a name that captures nothing gives no second error.
                    self.body.diagnostics.push(*error);
                    Bound { text, mark, is_mutable: false, binding: Binding::Refused, span, is_read_only: false }
                }
            });
        }
        captured
    }

    /// The local a capture names, or the error of a name that captures none.
    fn captured_local(&self, capture: Capture) -> Result<Bound<'checker>, Box<Diagnostic>> {
        let (text, span) = (self.view.token_text(capture.name), self.view.token_span(capture.name));
        if let Some(Binding::Uncaptured(declared)) = self.local_find(capture.name) {
            return Err(Box::new(Self::local_uncaptured_error(text, span, declared)));
        }
        let Some(position) = self.name_position(text, self.view.mark(capture.name)) else {
            let error = Diagnostic::error(Code::NameUnknown, format!("no local named `{text}` to capture"))
                .with_primary(span, "not a local here")
                .with_help("a capture list names locals and parameters; every constant is seen without it");
            return Err(Box::new(error));
        };
        let bound = Bound { binding: self.binding_at(position), ..self.names[position] };
        if capture.writes && !self.is_bound_writable(&bound) {
            let message = match bound.is_read_only {
                true => format!("`{text}` is captured to be read, so nothing inside captures it `mut`"),
                false => format!("`{text}` must be `let mut`"),
            };
            let error = Diagnostic::error(Code::PlaceInvalid, message)
                .with_primary(span, "captured `mut`")
                .with_secondary(bound.span, "not marked `mut`");
            return Err(Box::new(error));
        }
        Ok(bound)
    }

    fn is_bound_writable(&self, bound: &Bound<'checker>) -> bool {
        match bound.binding {
            Binding::Local(local) => self.body.locals[local as usize].mutable && !bound.is_read_only,
            Binding::Operand(operand) => self.is_operand_writable(operand),
            Binding::Capture(_) => !bound.is_read_only,
            // The error of the list's constant around the capture list is the only one.
            Binding::Enclosing => true,
            Binding::Context | Binding::Uncaptured(_) | Binding::Refused => false,
        }
    }

    fn outer_names_hide(&mut self, node: NodeIndex, captured: Vec<Bound<'checker>>) {
        let name_count = self.names.len();
        self.hidden_names.push(HiddenNames { mark: self.view.mark(node), name_count });
        self.names.extend(captured);
    }

    fn outer_names_show(&mut self) {
        if let Some(hidden) = self.hidden_names.pop() {
            self.names.truncate(hidden.name_count);
            self.ranges.scope_close(row_count(hidden.name_count));
        }
    }

    /// Whether a capture block around the statement being checked hides the name bound at `position`.
    pub(super) fn is_name_hidden(&self, position: usize) -> bool {
        let mark = self.names[position].mark;
        self.hidden_names.iter().any(|hidden| hidden.mark == mark && position < hidden.name_count)
    }

    /// Whether the capture block being checked may only read a local, whatever the local's declaration allows.
    pub(super) fn is_captured_read_only(&self, local: u32) -> bool {
        !self.hidden_names.is_empty() && self.local_bound(local).is_some_and(|bound| bound.is_read_only)
    }

    /// Reports the use of a local that the capture list around it does not name.
    pub(super) fn local_uncaptured_report(&mut self, name: &str, span: Span, declared: Span) {
        self.body.diagnostics.push(Self::local_uncaptured_error(name, span, declared));
    }

    fn local_uncaptured_error(name: &str, span: Span, declared: Span) -> Diagnostic {
        Diagnostic::error(Code::NameUnknown, format!("the capture list does not name `{name}`"))
            .with_primary(span, "not captured")
            .with_secondary(declared, "a local outside the block")
            .with_help(format!("write `{name}` in the list, or `mut {name}` to write it"))
    }
}

// ---------------------------------------------------------------------------------- the captures of a function literal

impl BodyChecker<'_> {
    /// The types of the locals a literal captures, in the order of its list, `None` where the list is in error.
    pub(super) fn captured_types(&self, literal: NodeIndex) -> Option<Vec<Type>> {
        let captures = self.captures_of(literal);
        let written = self.view.slot(literal, 0).map_or(0, |list| self.view.children(list).len());
        let mut names: Vec<&str> = captures.iter().map(|capture| self.view.token_text(capture.name)).collect();
        names.sort_unstable();
        names.dedup();
        if names.len() != written {
            return None;
        }
        captures.iter().map(|&capture| self.binding_type(self.captured_local(capture).ok()?.binding)).collect()
    }

    /// The type of what a name is bound to, `None` for one in error.
    pub(super) fn binding_type(&self, binding: Binding) -> Option<Type> {
        let written = match binding {
            Binding::Local(local) => self.body.locals[local as usize].local_type,
            Binding::Operand(operand) => self.operand_type_held(operand),
            Binding::Capture(index) => self.arguments[index as usize],
            Binding::Context | Binding::Enclosing | Binding::Uncaptured(_) | Binding::Refused => return None,
        };
        (!written.is_error()).then_some(written)
    }

    /// Reports what is wrong with a literal's capture list, once however often one of its names stands in it.
    pub(super) fn literal_captures_report(&mut self, literal: NodeIndex) -> u32 {
        self.capture_list_read(literal);
        self.error_expression()
    }

    /// The environment of a literal whose captures have types, of the literal's own type.
    pub(super) fn environment_make(&mut self, literal: NodeIndex, environment: Type) -> u32 {
        let mut fields = Vec::new();
        for (index, capture) in self.captures_of(literal).into_iter().enumerate() {
            let Some(binding) = self.local_find(capture.name) else { return self.error_expression() };
            let place = self.binding_place(binding);
            let captured = if capture.writes { self.address_push(place, true) } else { self.place_value(place) };
            fields.extend([index as u32, captured]);
        }
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(fields);
        let fields = [start, self.body.arguments.len() as u32];
        self.push(Expression::Struct { fields }, environment)
    }

    /// Declares the pointer to the environment as the literal's first local and binds the names of its captures.
    pub(super) fn captures_bind(&mut self, literal: NodeIndex, environment: Type) {
        self.body.locals.push(Local::new(environment, false));
        for (index, capture) in self.captures_of(literal).into_iter().enumerate() {
            self.names.push(Bound {
                text: self.view.token_text(capture.name),
                mark: self.view.mark(capture.name),
                is_mutable: false,
                binding: Binding::Capture(index as u32),
                span: self.view.token_span(capture.name),
                is_read_only: !capture.writes,
            });
        }
    }

    /// What a capture of the literal being checked means: the copy in its environment, or the local that a `mut` one
    /// points to. Each use reads the environment again, since none of them runs before every other.
    pub(super) fn captured_place(&mut self, index: u32) -> u32 {
        let environment_type = self.body.locals[ENVIRONMENT_LOCAL as usize].local_type;
        let Some((environment, _)) = environment_type.pointee(self.db) else { return self.error_place() };
        let Some(known) = environment.as_known_function(self.db) else { return self.error_place() };
        let field_type = captured_fields(self.db, known)[index as usize].field_type;

        let environment_pointer = self.place_push(Place::Local(ENVIRONMENT_LOCAL), environment_type);
        let environment_pointer = self.push(Expression::Read(environment_pointer), environment_type);
        let environment = self.place_push(Place::Pointee(environment_pointer), environment);
        let field = self.place_push(Place::Field { place: environment, index }, field_type);
        if !self.is_capture_mutable(index) {
            return field;
        }
        let local_type = self.arguments[index as usize];
        let local_pointer = self.push(Expression::Read(field), field_type);
        self.place_push(Place::Pointee(local_pointer), local_type)
    }

    fn is_capture_mutable(&self, index: u32) -> bool {
        matches!(self.parameters[index as usize].kind, CompileTimeKind::Capture { mutable: true })
    }

    /// The name of the capture that a place is, or is a part of, when it is captured to be read.
    pub(super) fn captured_name(&self, mut place: u32) -> Option<&str> {
        while let Place::Field { place: object, index } = self.body.places[place as usize] {
            let object_type = self.body.place_types[object as usize];
            if let Some(known) = object_type.as_known_function(self.db) {
                return Some(name_text(self.db, captured_fields(self.db, known)[index as usize].name));
            }
            place = object;
        }
        None
    }
}
