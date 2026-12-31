//! Built-in vectors and square matrices, R-045: their literals, lanes, swizzles, columns and operators. An operator
//! over lanes is the lane type's own intrinsic, R-116, applied lane by lane, so `language/core` declares each once.

use super::generics::instance_function;
use super::integers::Operand;
use super::literals::Item;
use super::operators::operators_find;
use super::shifts::is_shift;
use super::{BodyChecker, Expression, Implementation, Place, Type};
use crate::database::Instance;
use crate::diagnostic::{Code, Span};
use crate::lang::{Intrinsic, Lanes, Scalar};
use crate::precedence::FoldRef;
use crate::syntax::{NodeIndex, NodeKind};

/// The lanes' names in order; those past the fourth have none.
const LANE_NAMES: &str = "xyzw";

/// The operators that order two values, which vectors leave to named calls, R-110.
const ORDERINGS: &[&str] = &["<", "<=", ">", ">="];

/// What an operator does over a pair of operand types of which one has lanes.
enum LanesOperation {
    /// The lane type's intrinsic, over every lane, a scalar operand standing for each lane of a value of it.
    EachLane(Lanes),
    /// The matrix product, giving a value of the type.
    Product(Lanes),
}

/// An operand as an operator over lanes takes it.
#[derive(Clone, Copy)]
struct LanesOperand {
    /// Its type, read through a pointer where it is one.
    read: Type,
    /// Its lanes, `None` for a value without them.
    lanes: Option<Lanes>,
}

/// What `symbol` does over two operands of which one has lanes of `scalar`, R-045; `None` where it takes no such pair.
fn lanes_operation(symbol: &str, left: LanesOperand, right: LanesOperand, scalar: Type) -> Option<LanesOperation> {
    if ORDERINGS.contains(&symbol) {
        return None;
    }
    let Some(left_lanes) = left.lanes else { return lanes_scaled(symbol, right.lanes?, left, scalar) };
    let Some(right_lanes) = right.lanes else { return lanes_scaled(symbol, left_lanes, right, scalar) };
    let has_matrix = left_lanes.is_matrix() || right_lanes.is_matrix();
    if symbol == "*" && has_matrix {
        if left_lanes.lane != right_lanes.lane || left_lanes.count != right_lanes.count {
            return None;
        }
        // A matrix and a vector give a vector, two matrices a matrix.
        return Some(LanesOperation::Product(if left_lanes.is_matrix() { right_lanes } else { left_lanes }));
    }
    if left_lanes != right_lanes || (has_matrix && !matches!(symbol, "+" | "-" | "==" | "!=")) {
        return None;
    }
    Some(LanesOperation::EachLane(left_lanes))
}

/// `lanes_operation` of `lanes` and an operand without any: the lane's scalar beside a vector, or as a matrix's factor.
fn lanes_scaled(symbol: &str, lanes: Lanes, beside: LanesOperand, scalar: Type) -> Option<LanesOperation> {
    let is_taken = beside.read == scalar && (symbol == "*" || !lanes.is_matrix());
    is_taken.then_some(LanesOperation::EachLane(lanes))
}

impl BodyChecker<'_> {
    /// The vector or matrix a type is, itself or read through a pointer, R-283.
    pub(super) fn lanes_read(&self, written: Type) -> Option<(Type, Lanes)> {
        let read = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
        Some((read, read.as_lanes(self.db)?))
    }

    /// The type an untyped operand takes beside one of type `other`: a number a vector's lane type, and a `.{ ... }`
    /// the whole vector or matrix; `None` beside a type without lanes.
    pub(super) fn lanes_operand_type(&self, operand: Operand, other: Type) -> Option<Type> {
        let (read, lanes) = self.lanes_read(other)?;
        Some(match operand {
            Operand::Node(_) => read,
            _ => Type::scalar(lanes.lane),
        })
    }

    /// `left symbol right` where one of the two has lanes; `None` where neither has.
    pub(super) fn lanes_operator(&mut self, symbol: &str, operands: [u32; 2], operator: NodeIndex) -> Option<u32> {
        let types = operands.map(|operand| self.type_of(operand));
        let (_, lanes) = types.iter().find_map(|&written| self.lanes_read(written))?;
        let lane = lanes.lane;
        // An operand of `noreturn` leaves the choice to the other, R-282's.
        if types.iter().any(|written| written.is_never(self.db)) {
            return Some(self.value_waits("P2"));
        }
        let scalar = Type::scalar(lane);
        let [left, right] = types.map(|written| self.lanes_operand_read(written, scalar));
        let operation = lanes_operation(symbol, left, right, scalar);
        let intrinsic = operation.as_ref().and_then(|_| self.lane_intrinsic(symbol, scalar));
        let (Some(operation), Some(intrinsic)) = (operation, intrinsic) else {
            if !super::prelude_broken(self.db) {
                self.lanes_operator_error(symbol, [left.read, right.read], lane, operator);
            }
            return Some(self.error_expression());
        };
        for (operand, read) in operands.into_iter().zip([left.read, right.read]) {
            self.body.converted[operand as usize] = read;
        }
        let site = self.view.start(operator);
        Some(match operation {
            LanesOperation::Product(lanes) => {
                let [left, right] = operands;
                self.push_at(Expression::Product { left, right }, Type::lanes(self.db, lanes), site)
            }
            LanesOperation::EachLane(lanes) => {
                let written = match intrinsic.operation.is_compare() {
                    true => Type::scalar(Scalar::B8),
                    false => Type::lanes(self.db, lanes),
                };
                self.lanes_intrinsic(intrinsic, &operands, written, site)
            }
        })
    }

    /// Whether the language's operator takes two operands, of which one has lanes.
    pub(super) fn lanes_take(&self, symbol: &str, types: [Type; 2]) -> bool {
        self.lanes_result(symbol, types).is_some()
    }

    /// What the language's operator over two operands gives, of which one has lanes; `None` where it takes no such pair.
    pub(super) fn lanes_result(&self, symbol: &str, types: [Type; 2]) -> Option<Type> {
        if is_shift(symbol) {
            // The shift `std/core` declares for the lane type, which `shifts.rs` judges.
            let [value, count] = types;
            let (read, _) = self.lanes_read(value)?;
            return self.shift_takes(symbol, value, count).then_some(read);
        }
        let (_, lanes) = types.iter().find_map(|&written| self.lanes_read(written))?;
        let scalar = Type::scalar(lanes.lane);
        let [left, right] = types.map(|written| self.lanes_operand_read(written, scalar));
        let operation = lanes_operation(symbol, left, right, scalar)?;
        let is_compare = self.lane_intrinsic(symbol, scalar)?.operation.is_compare();
        Some(match operation {
            LanesOperation::EachLane(_) if is_compare => Type::scalar(Scalar::B8),
            LanesOperation::EachLane(lanes) | LanesOperation::Product(lanes) => Type::lanes(self.db, lanes),
        })
    }

    /// What the language's prefix operator over a vector gives, `name` such as `-_`: the vector itself.
    pub(super) fn lanes_prefix_result(&self, name: &str, written: Type) -> Option<Type> {
        let (read, lanes) = self.lanes_read(written).filter(|(_, lanes)| !lanes.is_matrix())?;
        self.lane_intrinsic(name, Type::scalar(lanes.lane)).map(|_| read)
    }

    /// An operand of type `written` beside lanes of `scalar`, a pointer to a vector, a matrix or the scalar read,
    /// R-283.
    fn lanes_operand_read(&self, written: Type, scalar: Type) -> LanesOperand {
        if let Some((read, lanes)) = self.lanes_read(written) {
            return LanesOperand { read, lanes: Some(lanes) };
        }
        let read = if written.reads_as(self.db, scalar) { scalar } else { written };
        LanesOperand { read, lanes: None }
    }

    /// A prefix operator over a vector, `-v`; `None` for an operand without lanes.
    pub(super) fn lanes_prefix(&mut self, symbol: &str, operand: u32, operator: NodeIndex) -> Option<u32> {
        let (read, lanes) = self.lanes_read(self.type_of(operand))?;
        let name = format!("{symbol}_");
        let intrinsic = self.lane_intrinsic(&name, Type::scalar(lanes.lane)).filter(|_| !lanes.is_matrix());
        let Some(intrinsic) = intrinsic else {
            // `~` and a signed integer's `-` are P2's on their scalars, R-116.
            if !lanes.is_matrix() && !lanes.lane.is_float() && matches!(symbol, "~" | "-") {
                return Some(self.value_waits("P2"));
            }
            let message = format!("no prefix operator `{symbol}` takes `{}`", self.name(read));
            self.error(Code::OperatorUnknown, message, self.view.token_span(operator), "this operator");
            return Some(self.error_expression());
        };
        self.body.converted[operand as usize] = read;
        Some(self.lanes_intrinsic(intrinsic, &[operand], read, self.view.start(operator)))
    }

    pub(super) fn lanes_intrinsic(&mut self, intrinsic: Intrinsic, operands: &[u32], written: Type, site: u32) -> u32 {
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(operands);
        let arguments = [start, self.body.arguments.len() as u32];
        self.push_at(Expression::Intrinsic { intrinsic, arguments }, written, site)
    }

    /// The intrinsic `language/core` declares an operator of the lane type as.
    fn lane_intrinsic(&self, symbol: &str, lane: Type) -> Option<Intrinsic> {
        let (found, _) = operators_find(self.db, symbol, lane, lane);
        let (declaration, _) = found.first.filter(|_| found.count == 1)?;
        match instance_function(self.db, Instance::of(self.db, declaration))?.implementation {
            Implementation::Intrinsic(intrinsic) => Some(intrinsic),
            _ => None,
        }
    }

    fn lanes_operator_error(&mut self, symbol: &str, types: [Type; 2], lane: Scalar, operator: NodeIndex) {
        let [left, right] = types.map(|written| self.name(written));
        let mut message = format!("no operator `{symbol}` takes `{left}` and `{right}`");
        if matches!(symbol, "/" | "%") && lane.is_signed() {
            let family = if symbol == "/" { "div" } else { "rem" };
            message.push_str(&format!(
                "; a signed division names its rounding, `math.{family}_truncate`, `math.{family}_floor` or \
                 `math.{family}_euclid`"
            ));
        } else if ORDERINGS.contains(&symbol) && types[0] == types[1] {
            message.push_str("; lanes are compared by a named call, `math.lanes_less(a, b)`");
        }
        self.error(Code::OperatorUnknown, message, self.view.token_span(operator), "this operator");
    }

    /// `.{ ... }` as a vector, its scalars and vectors laid out in order, or as a matrix, from its columns or from its
    /// elements column by column, R-045.
    pub(super) fn lanes_literal(&mut self, node: NodeIndex, items: &[Item], lanes: Lanes) -> u32 {
        let written = Type::lanes(self.db, lanes);
        let (scalar, column) = (Type::scalar(lanes.lane), Type::lanes(self.db, lanes.column()));
        let mut parts = Vec::with_capacity(items.len());
        let mut given = 0;
        let mut is_whole = true;
        if let Some(name) = items.iter().find_map(|item| item.name) {
            let message = format!("`{}` takes its lanes in order, without names", self.name(written));
            self.error(Code::FieldUnknown, message, self.view.token_span(name), "no such field");
            is_whole = false;
        }
        for item in items {
            if item.name.is_some() {
                self.fold_check(item.value, Some(Type::ERROR));
                continue;
            }
            let span = self.fold_span(item.value);
            let part = self.lanes_part(item.value, scalar, column);
            parts.push(part);
            let found = self.type_of(part);
            if found.is_error() {
                is_whole = false;
                continue;
            }
            match self.lanes_read(found) {
                // A matrix takes whole columns alone.
                Some((read, held)) if held.lane == lanes.lane && !held.is_matrix() => {
                    if lanes.is_matrix() && read != column {
                        self.coerce_at(part, span, column);
                        is_whole = false;
                    }
                    self.body.converted[part as usize] = read;
                    given += u32::from(held.count);
                }
                _ => {
                    let known = self.body.diagnostics.len();
                    self.coerce_at(part, span, scalar);
                    is_whole &= self.body.diagnostics.len() == known;
                    given += 1;
                }
            }
        }
        let columns_only = || {
            let is_column = |&part: &u32| self.body.converted[part as usize] == column;
            parts.iter().all(is_column) || !parts.iter().any(is_column)
        };
        let count = u32::from(lanes.count) * u32::from(lanes.columns);
        if is_whole && given != count {
            let message = format!("`{}` holds {count} lanes, given {given}", self.name(written));
            self.error(Code::ArgumentsInvalid, message, self.view.token_span(node), "another count");
            is_whole = false;
        } else if is_whole && lanes.is_matrix() && !columns_only() {
            let message = format!("`{}` takes its columns or its elements, never some of each", self.name(written));
            self.error(Code::ArgumentsInvalid, message, self.view.token_span(node), "both mixed");
            is_whole = false;
        }
        if !is_whole {
            return self.error_expression();
        }
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(parts);
        self.push(Expression::Lanes { parts: [start, self.body.arguments.len() as u32] }, written)
    }

    /// A value of a vector's literal: an untyped one takes the lane type, a `.{ ... }` inside a matrix a column's.
    pub(super) fn lanes_part(&mut self, value: FoldRef, scalar: Type, column: Type) -> u32 {
        let expected = match self.node_named(value) {
            Some(node) if self.view.kind(node) == NodeKind::Literal && self.takes_its_type(node) => Some(column),
            _ if self.is_fold_untyped(value) => Some(scalar),
            _ => None,
        };
        self.fold_check(value, expected)
    }

    /// `v.x` or `v.zyx` of the vector the place `object` holds, R-045.
    pub(super) fn swizzle_place(&mut self, object: u32, lanes: Lanes, name: &str, span: Span) -> Option<u32> {
        let written = self.name(Type::lanes(self.db, lanes));
        let lane_of = |letter: char| LANE_NAMES.find(letter).filter(|&lane| lane < usize::from(lanes.count));
        let named: Option<Vec<usize>> = name.chars().map(lane_of).collect();
        let named = named.filter(|named| !lanes.is_matrix() && (1..=LANE_NAMES.len()).contains(&named.len()));
        let Some(named) = named else {
            let message = match lanes.is_matrix() {
                true => format!("`{written}` has no field `{name}`; its column `i` is `m[i]`"),
                false => {
                    let names = &LANE_NAMES[..usize::from(lanes.count).min(LANE_NAMES.len())];
                    format!("`{written}` has no lanes `{name}`; a swizzle names one to four of `{names}`")
                }
            };
            self.error(Code::FieldUnknown, message, span, "no such lane");
            return None;
        };
        let scalar = Type::scalar(lanes.lane);
        // The lanes of a swizzle are lanes of what it reads.
        let (place, named) = match self.body.places[object as usize] {
            Place::Swizzle { place, lanes: outer } => {
                (place, named.into_iter().map(|lane| usize::from(outer[lane])).collect())
            }
            _ => (self.place_through(object), named),
        };
        self.lanes_store(place);
        if let [lane] = named[..] {
            let index = self.literal_push(lane as u128, Type::scalar(Scalar::U64));
            return Some(self.place_push(Place::Lane { place, index }, scalar));
        }
        let mut chosen = [0; LANE_NAMES.len()];
        for (slot, lane) in chosen.iter_mut().zip(&named) {
            *slot = *lane as u8;
        }
        let read = Type::lanes(self.db, Lanes::vector(lanes.lane, named.len() as u8));
        Some(self.place_push(Place::Swizzle { place, lanes: chosen }, read))
    }

    /// `v[i]`, a lane, or `m[i]`, a column, `i` of any integer type, trapping past the last, R-045, R-278.
    pub(super) fn lane_index(&mut self, node: NodeIndex, object: u32, lanes: Lanes, index: FoldRef) -> Option<u32> {
        let wide = Type::scalar(Scalar::U64);
        let is_literal = self.is_literal(index);
        let checked = self.fold_check(index, is_literal.then_some(wide));
        let written = self.type_of(checked);
        if written.is_error() {
            return None;
        }
        let read = written.pointee(self.db).map_or(written, |(pointee, _)| pointee);
        if !read.as_scalar().is_some_and(Scalar::is_integer) {
            let message = format!("an index is an integer, found `{}`", self.name(written));
            self.error(Code::TypeMismatch, message, self.fold_span(index), "no integer");
            return None;
        }
        self.body.converted[checked as usize] = read;
        // A swizzle's lanes have no order in memory, so its value is indexed.
        let place = match self.body.places[object as usize] {
            Place::Swizzle { .. } => {
                let value = self.place_value(object);
                self.place_push(Place::Value(value), self.type_of(value))
            }
            _ => self.place_through(object),
        };
        self.lanes_store(place);
        let (count, part) = match lanes.is_matrix() {
            true => (lanes.columns, Type::lanes(self.db, lanes.column())),
            false => (lanes.count, Type::scalar(lanes.lane)),
        };
        let site = self.index_site(node);
        let index = self.push_at(Expression::LaneIndex { index: checked, count: u32::from(count) }, wide, site);
        Some(self.place_push(Place::Lane { place, index }, part))
    }

    /// Keeps the local a lane is read or written in in memory, where its lanes have places.
    fn lanes_store(&mut self, place: u32) {
        if let Place::Local(local) = self.place_root(place) {
            self.body.locals[local as usize].addressed = true;
        }
    }
}
