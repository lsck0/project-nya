//! Places and structs: a member of a value or an import, an index, and the place an expression names, which it reads,
//! writes or points to, R-047, R-113, R-278. The item "structs and places" of P1a is this file's.

use super::calls::Receiver;
use super::candidates::WaitingCall;
use super::contexts::field_type_of;
use super::generics::{Members, members_of, parameter_field};
use super::integers::Operand;
use super::names::{Binding, Found, type_constant_seen};
use super::operator_uses::{OperandRead, OperatorWritten};
use super::uses::{Argument, CallSite, Fit, FitFunction, Scratch, Use, UseForm, row_count};
use super::{
    Block, BodyChecker, Expression, FieldSignature, Place, SITE_NONE, Statement, Type, is_meta, is_meta_handle,
    scope_path,
};
use crate::database::{self as queries, ScopeTarget, declaration_name, name_text};
use crate::diagnostic::{Applicability, Code, Diagnostic, FileId, Span};
use crate::exact::FoldValue;
use crate::lang::{META_FUNCTIONS_LATER, Scalar};
use crate::precedence::{FoldNode, FoldRef, Folded, is_declared};
use crate::query::Target;
use crate::syntax::{Fixity, NodeIndex, NodeKind, number_fault};

/// What an index chose: the place it names, or the use that chooses it once its place is used.
pub(super) enum Indexed {
    Place(u32),
    Waiting(u32),
}

/// `=` and R-116's compound assignments, whose list is fixed: any other symbol ending in `=` is an operator.
const ASSIGNMENTS: &[&str] = &["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="];

/// Whether the name after a `.` is a number that is no literal of R-262, which the parser reported.
pub(super) fn is_malformed_number(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_digit()) && number_fault(name.as_bytes()).is_some()
}

/// The assignment shape `(_[_] = _)`, by the name `Attachments` finds it by.
const INDEX_ASSIGN: &str = "_[_]=_";

impl BodyChecker<'_> {
    /// The place a node names, a value's own where it names none; `writing` when it is to be written or pointed to by a
    /// `*mut`, which picks an index's writing overload, R-278.
    pub(super) fn place_check(&mut self, node: NodeIndex, writing: bool) -> u32 {
        match self.view.kind(node) {
            NodeKind::Paren => match self.view.slot(node, 0) {
                Some(inner) => self.place_check(inner, writing),
                None => self.error_place(),
            },
            NodeKind::Member => self.member_place(node, writing),
            NodeKind::Index => self.index_place(node, writing),
            _ => {
                let checked = self.expression_check(node, None);
                self.place_of(checked)
            }
        }
    }

    pub(super) fn error_place(&mut self) -> u32 {
        let checked = self.error_expression();
        self.place_of(checked)
    }

    /// The value a place holds: a value itself, unless the place reads it as another type, as `same_bytes_push` does.
    pub(super) fn place_value(&mut self, place: u32) -> u32 {
        let written = self.body.place_types[place as usize];
        match self.body.places[place as usize] {
            Place::Value(value) if self.type_of(value) == written => value,
            _ => self.push_at(Expression::Read(place), written, self.place_site(place)),
        }
    }

    /// The site of a row that names a place: the name of the constant it is a part of, R-198, else none.
    pub(super) fn place_site(&self, mut place: u32) -> u32 {
        while let Place::Field { place: object, .. }
        | Place::Lane { place: object, .. }
        | Place::Swizzle { place: object, .. } = self.body.places[place as usize]
        {
            place = object;
        }
        let named = self.named_sites.binary_search_by_key(&place, |&(named, _)| named);
        named.map_or(SITE_NONE, |at| self.named_sites[at].1)
    }

    /// The place itself, or what it points to when it holds a pointer, R-283.
    pub(super) fn place_through(&mut self, place: u32) -> u32 {
        match self.body.place_types[place as usize].pointee(self.db) {
            Some((pointee, _)) => {
                let pointer = self.place_value(place);
                self.place_push(Place::Pointee(pointer), pointee)
            }
            None => place,
        }
    }

    /// The place an expression names, for a part of it: the place a read is of, or else the value itself.
    pub(super) fn place_of(&mut self, checked: u32) -> u32 {
        match self.body.expressions[checked as usize] {
            Expression::Read(place) => place,
            _ => self.place_push(Place::Value(checked), self.type_of(checked)),
        }
    }

    /// `T.zero` at `node`, a constant without a type that `found` is for the type `argument` of `T`, as a value of the type
    /// that a shape of the clause around states for it, R-223; `None` for any other constant.
    fn shape_constant_check(&mut self, node: NodeIndex, argument: Type, found: &Found) -> Option<u32> {
        let object = self.view.slot(node, 0)?;
        let constant = self.untyped_constant_of(found.declaration()?, node)?;
        let name = self.member_name(node).0;
        let stated = self.constant_type_stated(object, argument, name)?;
        Some(self.untyped_constant_into(constant, self.view.span(node), Some(stated)))
    }

    /// `object.name`: a declaration of a scope or a type, a field, or a type's parameter read as one, R-277.
    fn member_place(&mut self, node: NodeIndex, writing: bool) -> u32 {
        let Some(object) = self.view.slot(node, 0) else { return self.error_place() };
        let (name, _) = self.member_name(node);
        // `T.zero`, a constant of the type a parameter stands for in this instance.
        let argument = self.type_argument_find(object);
        let of_argument = argument.map(|argument| type_constant_seen(self.db, self.scope.file, argument, name));
        if let Some(found) = of_argument.or_else(|| self.member_named(node)) {
            let is_unknown = found == (Found::Nothing { silent: false });
            if is_unknown && let Some(value) = self.enum_member_value(node) {
                return self.place_of(value);
            }
            if is_unknown && self.enum_of_from_value(node).is_some() {
                // `from_value` has no declaration that a function value could name.
                let waiting = self.value_waits("P6");
                return self.place_of(waiting);
            }
            if is_unknown && self.names_variant(node) {
                let waiting = self.value_waits("P3");
                return self.place_of(waiting);
            }
            let of_shape = argument.and_then(|argument| self.shape_constant_check(node, argument, &found));
            let checked = of_shape.unwrap_or_else(|| self.declaration_value(found, name, node, None));
            return self.place_of(checked);
        }
        let start = self.expression_count();
        let object = self.place_check(object, writing);
        if writing && self.is_any_sealed(self.member_base(object)) {
            let message = "a `meta.Any` is read and never written, and `meta.any(&value)` builds one".to_owned();
            self.error(Code::PlaceInvalid, message, self.view.span(node), "a field of it");
            return self.error_place();
        }
        self.member_reached(node, object, start)
    }

    /// The place of a member whose object is the place `object`, checked from the row `start` on.
    fn member_reached(&mut self, node: NodeIndex, object: u32, start: u32) -> u32 {
        let (name, span) = self.member_name(node);
        let written = self.body.place_types[object as usize];
        if written.is_never(self.db) {
            return object;
        }
        // `.` reads through one pointer level, R-113.
        let pointee = written.pointee(self.db).map(|(pointee, _)| pointee);
        let object_type = pointee.unwrap_or(written);
        if let Some(argument) = parameter_field(self.db, object_type, name) {
            let Some(value) = argument.as_value(self.db) else { harness::not_supported("P5") };
            let reached = [start, self.body.expressions.len() as u32];
            let checked = self.literal_push(u128::from(value), Type::scalar(Scalar::U64));
            let checked = self.value_after(object, reached, checked);
            return self.place_of(checked);
        }
        let two_pointers = pointee.is_some_and(|pointee| pointee.is_pointer(self.db));
        if is_malformed_number(name) && !two_pointers {
            return self.error_place();
        }
        if let Some(lanes) = object_type.as_lanes(self.db) {
            return self.swizzle_place(object, lanes, name, span).unwrap_or_else(|| self.error_place());
        }
        let message = match members_of(self.db, object_type) {
            Members::Error => return self.error_place(),
            Members::Fields(_) if self.is_layout_hidden(object_type) => {
                if is_meta_handle(self.db, object_type) {
                    let waiting = self.value_waits("P5");
                    return self.place_of(waiting);
                }
                self.layout_hidden_text(object_type)
            }
            Members::Fields(fields) => {
                if let Some(place) = self.field_place(node, object, &fields) {
                    return place;
                }
                format!("`{}` has no field `{name}`", self.name(object_type))
            }
            _ if two_pointers => {
                format!("`.` reads through one pointer, and `{}` has two", self.name(written))
            }
            Members::Overlaid(_) => format!(
                "the members of `{}` share their bytes, and `meta.c_union_read(T, value)` reads one by its type",
                self.name(object_type)
            ),
            Members::Variants(_) | Members::Values(_) | Members::None => {
                format!("`{}` has no fields", self.name(object_type))
            }
        };
        self.error(Code::FieldUnknown, message, span, "no such field");
        self.error_place()
    }

    /// `value`, which the type of `place` alone gives, once what `reached` the place has run, R-326: a call or an index
    /// before the name may write or trap. A place that only locals and what they point to reach needs nothing run.
    fn value_after(&mut self, place: u32, reached: [u32; 2], value: u32) -> u32 {
        let mut root = self.place_root(place);
        let runs = loop {
            let (Place::Pointee(holder) | Place::Value(holder)) = root else { break None };
            match self.body.expressions[holder as usize] {
                Expression::Read(place) => root = self.place_root(place),
                _ => break Some(holder),
            }
        };
        let Some(runs) = runs else {
            self.unreached.extend(reached[0]..reached[1]);
            return value;
        };
        let start = self.body.statements.len() as u32;
        self.body.statements.push(Statement::Expression(runs));
        self.body.blocks.push(Block { statements: [start, start + 1], value: Some(value) });
        self.rows_extra.blocks += 1;
        self.rows_extra.statements += 2;
        self.unreached.extend(reached[0]..reached[1]);
        let block = (self.body.blocks.len() - 1) as u32;
        self.push(Expression::Block { block, target: None }, self.type_of(value))
    }

    /// The type a place's `.` reads the members of: its own or, of a pointer, what it points to, R-113.
    fn member_base(&self, object: u32) -> Type {
        let written = self.body.place_types[object as usize];
        written.pointee(self.db).map_or(written, |(pointee, _)| pointee)
    }

    /// Whether a struct is `@opaque` and the body stands outside its scope and those nested in it, R-133.
    pub(super) fn is_layout_hidden(&self, written: Type) -> bool {
        let Some((declaration, _)) = written.as_declared(self.db) else { return false };
        if !queries::declaration_signature(self.db, declaration).is_opaque {
            return false;
        }
        let own = scope_path(self.db, self.scope.file);
        let declaring = scope_path(self.db, declaration.file(self.db));
        let nested = own.strip_prefix(&*declaring);
        !nested.is_some_and(|below| below.is_empty() || below.starts_with('.'))
    }

    pub(super) fn layout_hidden_text(&self, written: Type) -> String {
        format!("`{}` is `@opaque`, so no other scope sees its fields", self.name(written))
    }

    /// Whether a member is a function that P5 brings: one of `std/meta` over declarations, or one attached to a type
    /// whose values compile time code alone reads, `meta.Diagnostic.error`.
    pub(super) fn is_meta_function_later(&self, node: NodeIndex, name: &str) -> bool {
        let object = (self.view.kind(node) == NodeKind::Member).then(|| self.view.slot(node, 0)).flatten();
        let Some((_, walk)) = object.and_then(|object| self.path_follow(object)) else { return false };
        match walk.found.scope(self.db) {
            Some(target) => {
                let Some(ScopeTarget::File(file)) = target else { return false };
                META_FUNCTIONS_LATER.contains(&name) && is_meta(self.db, file)
            }
            None => {
                let named = walk.found.declaration();
                named.is_some_and(|named| is_meta_handle(self.db, Type::named(self.db, named)))
            }
        }
    }

    /// Whether a type is `meta.Any` and the body stands outside `std/meta`, whose `any` alone builds one, R-225: what
    /// its pointer points to is of the type it names, which no other scope could promise.
    pub(super) fn is_any_sealed(&self, written: Type) -> bool {
        let Some(declaration) = written.as_named(self.db) else { return false };
        let file = declaration.file(self.db);
        // Nearly every type has another name, and the path of its file takes longer to compare.
        declaration_name(self.db, declaration) == "Any" && file != self.scope.file && is_meta(self.db, file)
    }

    /// The field that a member names of the struct a place holds or points to, `None` when it has none.
    fn field_place(&mut self, member: NodeIndex, object: u32, fields: &[FieldSignature]) -> Option<u32> {
        let (name, span) = self.member_name(member);
        let index = fields.iter().position(|field| name_text(self.db, field.name) == name)?;
        if let Some((owner, _)) = self.member_base(object).as_declared(self.db) {
            self.seen_at(member).uses(span, Target::Field { owner, index: index as u32 });
        }
        self.context_field_reached(&fields[index]);
        let field_type = field_type_of(self.db, self.member_base(object), fields, index);
        let place = self.place_through(object);
        Some(self.place_push(Place::Field { place, index: index as u32 }, field_type))
    }

    /// The value of the field that a member names of what a place holds or points to, for a call through it, R-263: a
    /// type has no field and attached function of one name, R-185.
    pub(super) fn field_value(&mut self, member: NodeIndex, object: u32) -> Option<u32> {
        let base = self.member_base(object);
        let Members::Fields(fields) = members_of(self.db, base) else { return None };
        if self.is_layout_hidden(base) {
            return None;
        }
        let field = self.field_place(member, object, &fields)?;
        Some(self.place_value(field))
    }

    /// `object[index]`, R-278: the place the pointer `(_[_])` returns points to, or the value it returns.
    fn index_place(&mut self, node: NodeIndex, writing: bool) -> u32 {
        let indexed = self.index_operand(node, writing);
        self.indexed_place(indexed)
    }

    /// The place that an index names, a use that still waits decided where nothing tells more.
    pub(super) fn indexed_place(&mut self, indexed: Indexed) -> u32 {
        match indexed {
            Indexed::Place(place) => place,
            Indexed::Waiting(waiting) => self.index_called(Operand::Use(waiting)),
        }
    }

    /// `index_place`, whose choice may wait for what its place is used for, R-282, as a call's does.
    pub(super) fn index_operand(&mut self, node: NodeIndex, writing: bool) -> Indexed {
        let Some((object, arguments)) = self.index_pieces(node) else { return Indexed::Place(self.error_place()) };
        let start = self.expression_count();
        // A call, a chain or an index that waits is the receiver that waits, as before a method, R-282.
        let object_writing = writing || self.receivers_written.contains(&object);
        let indexed = self.node_named(object.into()).filter(|&inner| self.view.kind(inner) == NodeKind::Index);
        let object_read = match indexed.map(|inner| self.index_operand(inner, object_writing)) {
            Some(Indexed::Waiting(waiting)) => Some(Operand::Use(waiting)),
            Some(Indexed::Place(place)) => {
                let reached = [start, self.expression_count()];
                let receiver = Receiver { place, node: object, reached, writing: object_writing };
                return self.index_reached(node, receiver, &arguments, writing);
            }
            None => self.object_operand(object),
        };
        let receiver = match object_read {
            None => self.receiver_reach(object, writing),
            Some(Operand::Use(waiting)) if !self.waiting_candidates(waiting, "_[_]").is_empty() => {
                let site = CallSite { named: object, span: self.view.token_span(node), trap: self.index_site(node) };
                let call =
                    WaitingCall { waiting, object, name: "_[_]", arguments: &arguments, writing, expected: None, site };
                let called = self.waiting_receiver_call(call);
                return self.index_result(called);
            }
            Some(Operand::Use(waiting)) if self.is_attached_to_none(&self.uses[waiting as usize].results(), "_[_]") => {
                let span = self.view.token_span(node);
                self.attached_missing_report("_[_]", &self.uses[waiting as usize].results(), span);
                return Indexed::Place(self.error_place());
            }
            Some(operand) => {
                let value = self.operand_place(operand, None);
                let place = self.place_of(value);
                Receiver { place, node: object, reached: [start, self.expression_count()], writing }
            }
        };
        self.index_reached(node, receiver, &arguments, writing)
    }

    /// An index or a member as a value: a view that its place chooses waits, R-278, and so does a field of one, and any
    /// other is what stands at its place.
    pub(super) fn member_waiting(&mut self, node: NodeIndex) -> Operand {
        let path = self.members_from_index(node);
        let Some((&index, members)) = path.as_ref().and_then(|path| path.split_first()) else {
            let place = self.place_check(node, false);
            return Operand::Checked(self.place_value(place));
        };
        let start = self.expression_count();
        let indexed = self.index_operand(index, false);
        // One that gives pointers names the places that they point to.
        if let Indexed::Waiting(waiting) = indexed
            && self.uses[waiting as usize].fits.iter().all(|fit| !fit.function.result().is_pointer(self.db))
        {
            if members.is_empty() {
                self.uses[waiting as usize].node = Some(node);
                return Operand::Use(waiting);
            }
            if let Some(fits) = self.member_fits(waiting, members) {
                let (_, span) = self.member_name(node);
                let mut member = Use::new(UseForm::Member, CallSite { named: node, span, trap: span.start });
                member.nodes.push(FoldRef::syntax(index));
                member.arguments.push(Argument::Use(waiting));
                member.fits = fits;
                member.node = Some(node);
                self.uses.push(member);
                return Operand::Use(row_count(self.uses.len()) - 1);
            }
        }
        let place = self.indexed_place(indexed);
        Operand::Checked(self.members_value(members, place, start))
    }

    /// The index that a member, or a member of a member, is of, and after it those members, the one beside it first.
    pub(super) fn members_from_index(&self, member: NodeIndex) -> Option<Scratch<NodeIndex>> {
        let mut path: Scratch<NodeIndex> = Scratch::new();
        let mut node = member;
        while self.view.kind(node) == NodeKind::Member {
            path.push(node);
            node = self.node_named(self.view.slot(node, 0)?.into())?;
        }
        path.push(node);
        path.reverse();
        (self.view.kind(node) == NodeKind::Index).then_some(path)
    }

    /// What `members` name in each view that an index may give; `None` where they name no field or the same in all of
    /// them, so that the place says nothing of the view.
    fn member_fits(&self, waiting: u32, members: &[NodeIndex]) -> Option<Scratch<Fit>> {
        let mut fits: Scratch<Fit> = Scratch::new();
        for view in self.uses[waiting as usize].fits.iter() {
            let mut result = view.function.result();
            for &member in members {
                result = self.field_type(member, result)?;
            }
            let function = FitFunction::Prefix { operand: [view.function.result()], result };
            let passing = view.passing;
            fits.push(Fit {
                candidate: None,
                arguments: Vec::new(),
                function,
                passing,
                is_open: false,
                is_unsettled: false,
            });
        }
        let first = fits.first()?.function.result();
        fits.iter().any(|fit| fit.function.result() != first).then_some(fits)
    }

    /// The type of the field that a member names of a value of the type `object`, or of what it points to.
    fn field_type(&self, member: NodeIndex, object: Type) -> Option<Type> {
        let object = self.pointee_or_self(object);
        let Members::Fields(fields) = members_of(self.db, object) else { return None };
        let (name, _) = self.member_name(member);
        let index = fields.iter().position(|field| name_text(self.db, field.name) == name)?;
        (!self.is_layout_hidden(object)).then(|| field_type_of(self.db, object, &fields, index))
    }

    /// The value of members of members, the first of what stands at `place`, which is checked from the row `start` on.
    pub(super) fn members_value(&mut self, members: &[NodeIndex], mut place: u32, start: u32) -> u32 {
        for &member in members {
            place = self.member_reached(member, place, start);
        }
        self.place_value(place)
    }

    /// The indexed object and the index.
    fn index_pieces(&mut self, node: NodeIndex) -> Option<(NodeIndex, Vec<FoldRef>)> {
        let object = self.view.slot(node, 0)?;
        let arguments = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
        if arguments.len() != 1 {
            harness::not_supported("P5");
        }
        Some((object, arguments.into_iter().map(FoldRef::syntax).collect()))
    }

    /// The indexed object as a receiver, and the index.
    fn index_parts(&mut self, node: NodeIndex, writing: bool) -> Option<(Receiver, Vec<FoldRef>)> {
        let (object, arguments) = self.index_pieces(node)?;
        Some((self.receiver_reach(object, writing), arguments))
    }

    fn index_reached(&mut self, node: NodeIndex, receiver: Receiver, index: &[FoldRef], writing: bool) -> Indexed {
        if let ([index], Some((_, lanes))) = (index, self.lanes_read(self.body.place_types[receiver.place as usize])) {
            return Indexed::Place(
                self.lane_index(node, receiver.place, lanes, *index).unwrap_or_else(|| self.error_place()),
            );
        }
        if let [index] = index
            && self.is_string(self.text_type(self.body.place_types[receiver.place as usize]))
            && self.is_integer_index(*index)
        {
            return Indexed::Place(self.string_index_refuse(node));
        }
        let (span, trap) = (self.view.token_span(node), self.index_site(node));
        let called = self.attached_operand(
            "_[_]",
            receiver,
            index,
            writing,
            None,
            CallSite { named: receiver.node, span, trap },
        );
        self.index_result(called)
    }

    /// Whether an index is an integer by its text alone: an untyped number or a local's name.
    fn is_integer_index(&self, index: FoldRef) -> bool {
        if let Ok(value) = self.untyped_value(index) {
            return matches!(value, FoldValue::Number(_));
        }
        let name = self.node_named(index).filter(|&node| self.view.kind(node) == NodeKind::Identifier);
        let Some(Binding::Local(local)) = name.and_then(|name| self.local_find(name)) else { return false };
        self.body.locals[local as usize].local_type.as_number(self.db).is_some_and(Scalar::is_integer)
    }

    /// The error of `line[2]`, R-107: a string has no element at an index, only bytes and characters.
    fn string_index_refuse(&mut self, node: NodeIndex) -> u32 {
        let bracket = self.index_site(node);
        let message = "a `String` has no integer index: its bytes are `.bytes()`, and `for` walks its characters";
        let error = Diagnostic::error(Code::TypeMismatch, message.to_owned())
            .with_primary(self.view.token_span(node), "an integer index")
            .with_help("index the bytes".to_owned())
            .with_edit(Applicability::Certain, Span::new(FileId(0), bracket, bracket), ".bytes()");
        self.body.diagnostics.push(error);
        self.error_place()
    }

    /// The place that the pointer an index chose points to, or the use that is to choose it.
    fn index_result(&mut self, called: Operand) -> Indexed {
        if let Operand::Use(waiting) = called {
            Indexed::Waiting(waiting)
        } else {
            Indexed::Place(self.index_called(called))
        }
    }

    /// The place that the pointer an index chose points to.
    fn index_called(&mut self, called: Operand) -> u32 {
        let checked = self.operand_place(called, None);
        let place = self.place_of(checked);
        self.place_through(place)
    }

    /// Whether a node of a chain is `=` or a compound assignment.
    pub(super) fn assigns(&self, node: NodeIndex) -> bool {
        self.view.is_infix(node) && ASSIGNMENTS.contains(&self.view.token_text(node))
    }

    /// `place = value`, R-047, the place before the value, R-326, or `place op= value`, which reads the place it writes,
    /// evaluated once, R-116; `None` for an expression that assigns nothing. The assignment shape `(_[_] = _)` takes the
    /// rightmost index where the type declares one, R-278.
    pub(super) fn assignment_check(&mut self, node: NodeIndex) -> Option<Statement> {
        if self.view.kind(node) != NodeKind::Chain {
            return None;
        }
        let operator = self.view.children(node).into_iter().find(|&child| self.assigns(child))?;
        let folded = self.folded;
        let assigned = match folded.root(node).map(FoldRef::get) {
            Some(Folded::Operator(root)) => folded.nodes[root as usize],
            _ => return Some(Statement::Expression(self.chain_check(node, None))),
        };
        // `=` binds loosest and never chains, so any other root stands beside a second one, the parser's error, R-116.
        if assigned.operator != operator {
            return Some(Statement::Expression(self.error_expression()));
        }
        let symbol = self.view.token_text(operator).strip_suffix('=').unwrap_or_default();
        let (named, span) = (self.node_named(assigned.left), self.fold_span(assigned.left));
        let written = match named.filter(|&node| self.view.kind(node) == NodeKind::Index) {
            Some(index) => {
                let Some((receiver, arguments)) = self.index_parts(index, true) else {
                    return Some(Statement::Expression(self.error_expression()));
                };
                if self.receiver_has(receiver, INDEX_ASSIGN) {
                    let checked = self.index_assign(index, receiver, arguments, assigned.right, symbol);
                    return Some(Statement::Expression(checked));
                }
                let indexed = self.index_reached(index, receiver, &arguments, true);
                let place = self.indexed_place(indexed);
                self.place_value(place)
            }
            None => match named {
                Some(node) => {
                    let place = self.place_check(node, true);
                    self.place_value(place)
                }
                None if self.joins_conditions(assigned.left) => self.condition_target_refuse(assigned.left, span),
                None => self.fold_check(assigned.left, None),
            },
        };
        let never = self.type_of(written).is_never(self.db);
        let place = self.place_named(written, named, span);
        let writable = place.is_some_and(|place| self.place_writable(place, span));
        let value = match place {
            Some(place) if !symbol.is_empty() => self.compound_check(place, assigned, symbol, span),
            Some(place) => self.fold_check(assigned.right, Some(self.body.place_types[place as usize])),
            // A target that never returns gives the value no type to take, and one in error takes any without a word.
            None => self.fold_check(assigned.right, (!never).then_some(Type::ERROR)),
        };
        Some(match place {
            Some(place) if writable => {
                Statement::Assign { place, value: self.niche_write_refuse(value, place, assigned) }
            }
            None if never => {
                self.unreached.push(value);
                Statement::Expression(written)
            }
            _ => Statement::Expression(self.error_expression()),
        })
    }

    /// Whether the last operator of a tree is `and`, `or` or `not`, which the expansion leaves before an `=`.
    fn joins_conditions(&self, root: FoldRef) -> bool {
        let Folded::Operator(last) = root.get() else { return false };
        matches!(self.view.token_text(self.folded.nodes[last as usize].operator), "and" | "or" | "not")
    }

    /// The error of `ready and done = true;`, whose target is a condition, beside the mistakes of its operands.
    fn condition_target_refuse(&mut self, target: FoldRef, span: Span) -> u32 {
        let Folded::Operator(last) = target.get() else { panic!("a condition of `and`, `or` or `not` is an operator") };
        let folded = self.folded;
        for index in folded.tree_nodes(last) {
            let node = folded.nodes[index];
            for side in [node.left, node.right] {
                if let Folded::Syntax(operand) = side.get() {
                    let operand = self.operand_of(operand);
                    self.operand_alone(operand);
                }
            }
        }
        self.value_place_refuse(span);
        self.error_expression()
    }

    /// `object[index] = value` through the assignment shape its type declares, R-278.
    fn index_assign(
        &mut self,
        node: NodeIndex,
        receiver: Receiver,
        mut arguments: Vec<FoldRef>,
        value: FoldRef,
        symbol: &str,
    ) -> u32 {
        if !symbol.is_empty() {
            // One that reads the element first, R-116, comes with the operators of declared types.
            self.fold_check(value, None);
            return self.value_waits("P2");
        }
        arguments.push(value);
        let (span, trap) = (self.view.token_span(node), self.index_site(node));
        self.attached_call(INDEX_ASSIGN, receiver, &arguments, true, span, trap)
    }

    /// Where an index traps, R-121: its `[`, with which the list of its arguments starts.
    pub(super) fn index_site(&self, node: NodeIndex) -> u32 {
        let bracket = self.view.slot(node, 1).unwrap_or(node);
        self.view.start(bracket)
    }

    /// The value `place op= right` writes: the operator over the place read and `right`, R-116.
    fn compound_check(&mut self, place: u32, assigned: FoldNode, symbol: &str, span: Span) -> u32 {
        let FoldNode { left, right, operator, .. } = assigned;
        let place_type = self.body.place_types[place as usize];
        let read = self.push(Expression::Read(place), place_type);
        let operand = self.fold_operand(right, None);
        let read = [
            OperandRead { operand: Operand::Checked(read), side: left },
            OperandRead { operand: self.operand_reach(operand), side: right },
        ];
        let joined = self.binary_symbol_operand(read, OperatorWritten { name: symbol, operator });
        let joined = self.operand_place(joined, Some(place_type));
        self.coerce_at(joined, span, place_type);
        joined
    }

    /// The node an operand is written as, the parentheses around it unwrapped; `None` for an operator's result.
    pub(super) fn node_named(&self, operand: FoldRef) -> Option<NodeIndex> {
        let Folded::Syntax(mut node) = operand.get() else { return None };
        while let Some(inner) = self.view.slot(node, 0).filter(|_| self.view.kind(node) == NodeKind::Paren) {
            node = inner;
        }
        Some(node)
    }

    /// The local, constant or value a place is a part of, or the pointee it is a part of.
    pub(super) fn place_root(&self, place: u32) -> Place {
        self.body.place_root(place)
    }

    /// Whether a place is a vector's lane, a swizzle or a matrix's column, which are written and have no address,
    /// R-045.
    fn is_lane(&self, place: u32) -> bool {
        matches!(self.body.places[place as usize], Place::Lane { .. } | Place::Swizzle { .. })
    }

    /// Whether an expression is written as a name, in parentheses or not.
    pub(super) fn is_name(&self, mut written: Option<NodeIndex>) -> bool {
        while let Some(node) = written.filter(|&node| self.view.kind(node) == NodeKind::Paren) {
            written = self.view.slot(node, 0);
        }
        written.is_some_and(|node| matches!(self.view.kind(node), NodeKind::Identifier | NodeKind::Member))
    }

    /// The place `checked`, written as the node `named` or as an operator's result at `span`, names, R-113: a local, a
    /// pointee, a field of either, or a constant's bytes. `None` for a `noreturn` value, which ends the path before any
    /// place is wanted, and after the error of what is none of them.
    fn place_named(&mut self, checked: u32, named: Option<NodeIndex>, span: Span) -> Option<u32> {
        let written = self.type_of(checked);
        if written.is_error() || written.is_never(self.db) {
            return None;
        }
        match self.body.expressions[checked as usize] {
            Expression::Read(place) if !matches!(self.place_root(place), Place::Value(_)) => Some(place),
            // A number a name gives is a constant's.
            Expression::Integer(number) | Expression::Float(number) if self.is_name(named) => {
                self.unreached.push(checked);
                Some(self.place_push(Place::Constant(number), written))
            }
            _ => {
                self.value_place_refuse(span);
                None
            }
        }
    }

    fn value_place_refuse(&mut self, span: Span) {
        let message =
            "this is a value and no place: a place is a local, a field or what a pointer points to".to_owned();
        self.error(Code::PlaceInvalid, message, span, "no place");
    }

    /// The local a place is a part of or reached through, by the name the user gave it.
    pub(super) fn root_name(&self, place: u32) -> Option<&str> {
        let local = match self.place_root(place) {
            Place::Pointee(pointer) => match self.body.expressions[pointer as usize] {
                Expression::Read(place) => self.place_root(place),
                _ => return None,
            },
            root => root,
        };
        if let Place::Local(local) = local { self.local_name(local) } else { None }
    }

    /// Whether `mut` marks a place, R-047: a `let mut` local, the pointee of a `*mut T`, or a field of either.
    pub(super) fn is_writable(&self, place: u32) -> bool {
        match self.place_root(place) {
            Place::Local(local) => self.body.locals[local as usize].mutable && !self.is_captured_read_only(local),
            Place::Pointee(pointer) => self.type_of(pointer).pointee(self.db).is_some_and(|(_, mutable)| mutable),
            Place::Constant(_) | Place::Named(_) | Place::Value(_) => false,
            Place::Field { .. } | Place::Lane { .. } | Place::Swizzle { .. } => panic!("a root is part of no place"),
        }
    }

    /// `is_writable`, with an error at `span` for a place that is not.
    fn place_writable(&mut self, place: u32, span: Span) -> bool {
        if let Place::Swizzle { lanes, .. } = self.body.places[place as usize] {
            let count =
                self.body.place_types[place as usize].as_lanes(self.db).map_or(0, |held| usize::from(held.count));
            if (1..count).any(|index| lanes[..index].contains(&lanes[index])) {
                let message = "a swizzle that names a lane twice is read and never written".to_owned();
                self.error(Code::PlaceInvalid, message, span, "a lane named twice");
                return false;
            }
        }
        if self.is_writable(place) {
            return true;
        }
        let root = self.place_root(place);
        if let Place::Local(local) = root
            && self.body.locals[local as usize].mutable
            && let Some(name) = self.local_name(local)
        {
            let error = Diagnostic::error(Code::PlaceInvalid, format!("`{name}` is captured to be read"))
                .with_primary(span, "written here")
                .with_help(format!("capture it as `mut {name}`"));
            self.body.diagnostics.push(error);
            return false;
        }
        if let Some(name) = self.captured_name(place) {
            let error = Diagnostic::error(Code::PlaceInvalid, format!("`{name}` is captured to be read"))
                .with_primary(span, "written here")
                .with_help(format!("capture it as `mut {name}`"));
            self.body.diagnostics.push(error);
            return false;
        }
        let message = match root {
            Place::Local(local) => match self.local_name(local) {
                Some(name) => format!("`{name}` must be `let mut`"),
                None => "only a local declared `let mut` is written, and a parameter never is".to_owned(),
            },
            Place::Pointee(pointer) => {
                let written = self.name(self.type_of(pointer));
                let holder = self
                    .root_name(place)
                    .map_or(format!("`{written}`"), |name| format!("`{name}` is a `{written}`, which"));
                format!("{holder} only reads what it points to; writing takes a `*mut` pointer")
            }
            Place::Constant(_) | Place::Named(_) => "a constant is read-only memory".to_owned(),
            _ => panic!("a place's root is a local, a pointee or a constant"),
        };
        let error = Diagnostic::error(Code::PlaceInvalid, message).with_primary(span, "not marked `mut`").with_help(
            "a parameter is never written: a `let mut` holds a copy of it, and a `*mut` writes its caller's",
        );
        self.body.diagnostics.push(error);
        false
    }

    /// A prefix operator, the tree `root`, over its operand: `&place`, `&mut place` and `*pointer`, R-113, which no
    /// `std` declares, R-192, neighbouring symbols one token, or the `-` of a negated number. The others are overloads
    /// of R-192's.
    pub(super) fn prefix_check(&mut self, prefix: FoldNode, operand: Operand, root: FoldRef) -> Operand {
        let FoldNode { operator, right: side, .. } = prefix;
        let symbol = self.view.token_text(operator);
        let written = self.node_named(side);
        if let ("-", Some(number)) = (symbol, written.filter(|&node| self.view.kind(node) == NodeKind::Number)) {
            return Operand::Negated { operator, number };
        }
        if symbol.bytes().any(|byte| !matches!(byte, b'&' | b'*')) {
            if let Some(folded) = self.prefix_operand_fold(symbol, operand, operator, root) {
                return folded;
            }
            let operand = self.operand_reach(operand);
            let read = OperandRead { operand, side };
            let named = OperatorWritten { name: symbol, operator };
            let open = self.untyped_operator_open(&[read], root, named);
            if let Some(chosen) = open.or_else(|| self.prefix_symbol_operand(read, named)) {
                return chosen;
            }
            let checked = self.operand_value(operand, None);
            return Operand::Checked(self.prefix_operator_check(checked, symbol, operator));
        }
        if symbol.contains("**") {
            let message = "an expression reads through one pointer; bind the inner one to a `let`".to_owned();
            self.error(Code::PlaceInvalid, message, self.view.token_span(operator), "a second level");
            return Operand::Checked(self.error_expression());
        }
        let marked = written
            .filter(|&node| symbol.ends_with('&') && self.view.kind(node) == NodeKind::Mut)
            .and_then(|node| self.view.slot(node, 0));
        let mut checked = match marked.or(written.filter(|_| symbol.ends_with('&'))) {
            Some(node) => {
                let place = self.place_check(node, marked.is_some());
                self.place_value(place)
            }
            None => self.operand_value(operand, None),
        };
        let span = marked.map_or_else(|| self.fold_span(side), |place| self.view.span(place));
        let mut named = marked.or(written);
        for (index, byte) in symbol.bytes().enumerate().rev() {
            checked = match byte {
                b'&' => self.address_of(checked, named, span, marked.is_some() && index + 1 == symbol.len()),
                _ => self.pointee_of(checked, operator),
            };
            named = None;
        }
        Operand::Checked(checked)
    }

    /// An operator without an operand, as `x = &;` holds: R-257 reads it as one that takes none, and no declaration of
    /// this phase is one. One that stands before or between operands is missing them, the parser's error.
    pub(super) fn operator_alone(&mut self, operator: NodeIndex) -> u32 {
        let symbol = self.view.token_text(operator);
        if self.view.fixity(operator) == Fixity::Nullary {
            let message = match symbol {
                "&" => "`&` points to the place after it, `&x`, and none stands there".to_owned(),
                "*" => "`*` reads the pointer after it, `*x`, and none stands there".to_owned(),
                _ => format!("no operator `{symbol}` stands without an operand"),
            };
            self.error(Code::OperatorUnknown, message, self.view.token_span(operator), "no operand");
        }
        self.error_expression()
    }

    /// A prefix operator that `std` declares, R-192, over the operand `checked` or what it points to, R-283.
    pub(super) fn prefix_operator_check(&mut self, checked: u32, symbol: &str, operator: NodeIndex) -> u32 {
        let written = self.type_of(checked);
        if written.is_error() {
            return self.error_expression();
        }
        if written.is_never(self.db) {
            return checked;
        }
        if let Some(checked) = self.lanes_prefix(symbol, checked, operator) {
            return checked;
        }
        let name = format!("{symbol}_");
        let pointee = written.pointee(self.db).map(|(pointee, _)| pointee);
        for read in [Some(written), pointee].into_iter().flatten() {
            let (found, lost) = self.operators_seen(&name, read, read);
            if lost || found.mistaken {
                return self.error_expression();
            }
            let (Some((declaration, _)), 1) = (found.first, found.count) else { continue };
            if read != written {
                self.body.converted[checked as usize] = read;
            }
            let span = self.view.token_span(operator);
            self.seen_at(operator).uses(span, Target::Declaration(declaration));
            return self.operator_call(declaration, &[checked], span, self.view.start(operator));
        }
        if let Some(called) = self.inherited_operator_call(OperatorWritten { name: &name, operator }, &[checked]) {
            return called;
        }
        if !is_declared(self.db, symbol, Fixity::Prefix) {
            return self.undeclared_prefix_refuse(symbol, operator);
        }
        self.operator_lacked(&name, &[written], operator)
    }

    /// The error of a prefix symbol that no scope declares, `!ready`, which another language's `!` often is, R-101.
    fn undeclared_prefix_refuse(&mut self, symbol: &str, operator: NodeIndex) -> u32 {
        let span = self.view.token_span(operator);
        let message = format!("no scope declares a prefix operator `{symbol}`");
        let error = Diagnostic::error(Code::OperatorUnknown, message).with_primary(span, "this operator");
        self.body.diagnostics.push(match symbol {
            "!" => error.with_help("a condition is negated by `not`, `not ready`").with_edit(
                Applicability::Suggested,
                span,
                "not ",
            ),
            _ => error,
        });
        self.error_expression()
    }

    /// The pointer to the place `checked`, written as `named` or an operator's result at `span`, names.
    fn address_of(&mut self, checked: u32, named: Option<NodeIndex>, span: Span, mutable: bool) -> u32 {
        if self.type_of(checked).is_never(self.db) {
            return checked;
        }
        let Some(place) = self.place_named(checked, named, span) else { return self.error_expression() };
        if mutable && !self.place_writable(place, span) {
            return self.error_expression();
        }
        if self.is_lane(place) {
            let message = "a lane, a swizzle and a matrix's column have no address".to_owned();
            self.error(Code::PlaceInvalid, message, span, "no address");
            return self.error_expression();
        }
        self.address_push(place, mutable)
    }

    /// `address_of` for a receiver, whose value without storage a reading pointer may hold for the call.
    pub(super) fn receiver_address(&mut self, receiver: Receiver, mutable: bool) -> u32 {
        if !mutable {
            if self.is_lane(receiver.place) {
                // Passed as a value is, R-045.
                let value = self.place_value(receiver.place);
                let place = self.place_push(Place::Value(value), self.type_of(value));
                return self.address_push(place, false);
            }
            return self.address_push(receiver.place, false);
        }
        let place = if receiver.writing { receiver.place } else { self.receiver_again(receiver) };
        let checked = self.place_value(place);
        let named = self.node_named(FoldRef::syntax(receiver.node));
        self.address_of(checked, named, self.view.span(receiver.node), true)
    }

    /// The place of a receiver that was reached to be read, reached to be written; nothing uses its first rows. Each
    /// receiver is reached again once, those inside it being known by then, so nesting costs its square at most.
    fn receiver_again(&mut self, receiver: Receiver) -> u32 {
        self.receivers_written.insert(receiver.node);
        self.unreached.extend(receiver.reached[0]..receiver.reached[1]);
        let (extra, held) = (self.rows_extra, self.body.rows_held());
        let place = self.place_check(receiver.node, true);
        // What a receiver inside this one added counts among these rows.
        self.rows_extra = extra.with(self.body.rows_held(), 1).with(held, -1);
        place
    }

    /// The address of a place, whose local then keeps storage of its own.
    pub(super) fn address_push(&mut self, place: u32, mutable: bool) -> u32 {
        if let Place::Local(local) = self.place_root(place) {
            self.body.locals[local as usize].addressed = true;
        }
        let pointer = self.body.place_types[place as usize].pointer_to(self.db, mutable);
        self.push_at(Expression::Address(place), pointer, self.place_site(place))
    }

    /// The value the pointer `checked` points to.
    pub(super) fn pointee_of(&mut self, checked: u32, operator: NodeIndex) -> u32 {
        let written = self.type_of(checked);
        match written.pointee(self.db) {
            Some((pointee, _)) => {
                let place = self.place_push(Place::Pointee(checked), pointee);
                self.push(Expression::Read(place), pointee)
            }
            None if written.is_error() => self.error_expression(),
            None if written.is_never(self.db) => checked,
            None => {
                let message =
                    format!("prefix `*` reads what a pointer points to, and `{}` is none", self.name(written));
                self.error(Code::OperatorUnknown, message, self.view.token_span(operator), "of no pointer");
                self.error_expression()
            }
        }
    }
}
