//! `@niche(value)`, R-330: the one value of a distinct integer, or of a struct's first field, that is no value of its
//! type, which `?T` uses as `.none` at no extra byte.
//!
//! 1. `niche_read` reads the mark of a declaration into its signature.
//! 2. `Type::niche` gives a type's niche, from which `type_layout` lays out its `?T`.
//! 3. `integer_place` and `niche_literal_refuse` refuse the niche where it is written as a literal.
//! 4. `niche_refuse` makes each other value of such a type trap with kind `tag` where it is built as its niche, a write
//!    to the field that holds the niche, `niche_write_refuse`, among them.

use super::signatures::SignatureReader;
use super::uses::row_count;
use super::{BodyChecker, Db, Expression, Pattern, Place, SignatureKind, Type, type_name};
use crate::database as queries;
use crate::diagnostic::{Code, Span};
use crate::lang::{self, Scalar, TrapKind};
use crate::precedence::FoldNode;
use crate::syntax::NodeIndex;

/// `@niche(value)` as written.
#[derive(Clone, Copy)]
pub(super) struct NicheMark {
    pub(super) span: Span,
    pub(super) value: NodeIndex,
}

/// The bits of a niche as a signature holds them, the low and the high word as types, which take four bytes each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NicheBits([Type; 2]);

/// The bits that are no value, and the integer type of what would hold them, which lies at offset 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Niche {
    pub scalar: Scalar,
    pub bits: u128,
}

impl NicheBits {
    fn new(db: Db<'_>, bits: u128) -> Self {
        Self([Type::value(db, bits as u64), Type::value(db, (bits >> 64) as u64)])
    }

    fn bits(self, db: Db<'_>) -> u128 {
        let [low, high] = self.0.map(|word| u128::from(word.as_value(db).unwrap_or_default()));
        high << 64 | low
    }
}

impl Type {
    /// The niche that the type's declaration states.
    pub fn niche(self, db: Db<'_>) -> Option<Niche> {
        let (declaration, _) = self.as_declared(db)?;
        let signature = queries::declaration_signature(db, declaration);
        let bits = signature.niche?.bits(db);
        Some(Niche { scalar: niche_scalar(&signature.kind)?, bits })
    }
}

/// Why the bits of a literal are no value of `written`, `None` where they are one.
pub(super) fn niche_literal_problem(db: Db<'_>, written: Type, bits: u128) -> Option<String> {
    let niche = written.niche(db).filter(|niche| niche.bits == bits)?;
    Some(format!("{} is the `@niche` of `{}` and no value of it", niche.scalar.integer(bits), type_name(db, written)))
}

/// The integer type that holds the niche of a declaration, `None` for one that has no place for it.
fn niche_scalar(kind: &SignatureKind) -> Option<Scalar> {
    let holder = if let SignatureKind::Struct(fields) = kind {
        fields.first()?.field_type
    } else {
        let SignatureKind::Distinct { base, .. } = kind else { return None };
        *base
    };
    holder.as_scalar().filter(|scalar| scalar.is_integer())
}

impl SignatureReader<'_> {
    /// The constant `kind`, whose value stands at `span`, or the error of one that is the niche of its type.
    pub(super) fn niche_constant_refuse(&mut self, kind: SignatureKind, span: Span) -> SignatureKind {
        let SignatureKind::Integer { value, declared: Some(declared) } = &kind else { return kind };
        let Some(scalar) = declared.as_number(self.db).filter(|scalar| scalar.is_integer()) else { return kind };
        let Ok(bits) = lang::integer_literal(scalar, *value) else { return kind };
        let Some(message) = niche_literal_problem(self.db, *declared, bits) else { return kind };
        self.error(Code::LiteralInvalid, message, span, "the niche");
        SignatureKind::Error
    }

    /// The bits of the niche that a declaration's `@niche` states, `None` once a diagnostic refused it.
    pub(super) fn niche_read(&mut self, mark: Option<NicheMark>, kind: &SignatureKind) -> Option<NicheBits> {
        let mark = mark.filter(|_| *kind != SignatureKind::Error)?;
        let Some(scalar) = niche_scalar(kind) else {
            let message = "`@niche` marks a distinct integer or a struct whose first field is an integer".to_owned();
            self.error(Code::MarkInvalid, message, mark.span, "on none");
            return None;
        };
        let integer = self.stated_integer_read(mark.value, Some(scalar), "a niche")?;
        match lang::integer_literal(scalar, integer) {
            Ok(bits) => Some(NicheBits::new(self.db, bits)),
            Err(_) => {
                let (minimum, maximum) = scalar.range();
                let message = format!("the niche {integer} is out of the range of `{scalar}`, {minimum} to {maximum}");
                self.error(Code::LiteralInvalid, message, self.view.span(mark.value), "out of range");
                None
            }
        }
    }
}

impl BodyChecker<'_> {
    /// The bits of the literal at `span` as a value of the integer type `target`, or the error of its niche.
    pub(super) fn integer_place(&mut self, bits: u128, target: Type, span: Span) -> u32 {
        match niche_literal_problem(self.db, target, bits) {
            Some(message) => self.niche_error(message, span),
            None => self.literal_push(bits, target),
        }
    }

    /// `number`, the literal at `span` that the field of `written` which holds its niche is given, or its error.
    pub(super) fn niche_literal_refuse(&mut self, number: u32, written: Type, span: Span) -> u32 {
        let Expression::Integer(index) = self.body.expressions[number as usize] else { return number };
        match niche_literal_problem(self.db, written, self.body.integers[index as usize]) {
            Some(message) => self.niche_error(message, span),
            None => number,
        }
    }

    fn niche_error(&mut self, message: String, span: Span) -> u32 {
        self.error(Code::LiteralInvalid, message, span, "the niche");
        self.error_expression()
    }

    /// `value`, which `assigned` writes to `place`: where the place is the field that holds the niche of its struct, the
    /// write builds a value of the struct.
    pub(super) fn niche_write_refuse(&mut self, value: u32, place: u32, assigned: FoldNode) -> u32 {
        let Place::Field { place: holder, index: 0 } = self.body.places[place as usize] else { return value };
        let written = self.body.place_types[holder as usize];
        if written.niche(self.db).is_none() {
            return value;
        }
        let is_literal = self.is_literal(assigned.right);
        let value =
            if is_literal { self.niche_literal_refuse(value, written, self.fold_span(assigned.right)) } else { value };
        self.niche_refuse(value, written, self.view.start(assigned.operator))
    }

    /// `number`, which becomes a value of `written`, or what holds its niche: where it is the niche the program traps at
    /// `site`. `switch number { case <niche>: { trap }; case bound: { bound }; }`.
    pub(super) fn niche_refuse(&mut self, number: u32, written: Type, site: u32) -> u32 {
        let Some(niche) = written.niche(self.db) else { return number };
        if let Expression::Integer(index) = self.body.expressions[number as usize]
            && self.body.integers[index as usize] != niche.bits
        {
            return number;
        }
        let Some(noreturn) = self.noreturn() else { return number };
        let given = self.type_of(number);
        if given.is_error() || given == noreturn {
            return number;
        }
        let scalar = Type::scalar(niche.scalar);
        self.body.converted[number as usize] = scalar;
        self.rows_unwritten(|checker| {
            let start = row_count(checker.body.text.len());
            let message = format!("the niche of `{}` is no value of it", checker.name(written));
            checker.body.text.extend(message.as_bytes());
            let trap = Expression::Trap { kind: TrapKind::Tag, start, end: row_count(checker.body.text.len()) };
            let trap = checker.push_at(trap, noreturn, site);
            let refused = checker.bits_matched(niche.bits);
            let refused = checker.pattern_push(refused, scalar);
            let refused = checker.arm_of_patterns([refused, refused + 1], trap);
            let bound = checker.payload_bind(scalar);
            let taken = checker.pattern_push(Pattern::Bind(bound.local), scalar);
            let taken = checker.arm_of_patterns([taken, taken + 1], bound.read);
            let arms = checker.arms_push(vec![refused, taken]);
            checker.push(Expression::Switch { scrutinee: number, arms }, scalar)
        })
    }
}
