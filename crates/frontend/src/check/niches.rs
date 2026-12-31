//! `@niche(value)`, R-330: the one value of a distinct integer, or of a struct's first field, that is no value of its
//! type, which `?T` uses as `.none` at no extra byte.
//!
//! 1. `niche_read` reads the mark of a declaration into its signature.
//! 2. `Type::niche` gives a type's niche, from which `type_layout` lays out its `?T`.
//! 3. `niche_refuse` makes each value of such a type trap with kind `tag` where it is built as its niche.

use super::signatures::SignatureReader;
use super::{BodyChecker, Db, Expression, Pattern, SignatureKind, Type};
use crate::database as queries;
use crate::diagnostic::{Code, Span};
use crate::lang::{self, Scalar, TrapKind};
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

/// The integer type that holds the niche of a declaration, `None` for one that has no place for it.
fn niche_scalar(kind: &SignatureKind) -> Option<Scalar> {
    let holder = match kind {
        SignatureKind::Distinct { base, .. } => *base,
        SignatureKind::Struct(fields) => fields.first()?.field_type,
        _ => return None,
    };
    holder.as_scalar().filter(|scalar| scalar.is_integer())
}

impl SignatureReader<'_> {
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
    /// `number`, which becomes a value of `written`, or what holds its niche: where it is the niche the program traps at
    /// `site`. `switch number { case <niche>: { trap }; case bound: { bound }; }`.
    pub(super) fn niche_refuse(&mut self, number: u32, written: Type, site: u32) -> u32 {
        let Some(niche) = written.niche(self.db) else { return number };
        if let Expression::Integer(index) = self.body.expressions[number as usize]
            && self.body.integers[index as usize] != niche.bits
        {
            return number;
        }
        let Some(noreturn) = self.noreturn().filter(|_| !self.type_of(number).is_error()) else { return number };
        self.rows_unwritten(|checker| checker.niche_switch_push(number, written, niche, noreturn, site))
    }

    fn niche_switch_push(&mut self, number: u32, written: Type, niche: Niche, noreturn: Type, site: u32) -> u32 {
        let scalar = Type::scalar(niche.scalar);
        self.body.converted[number as usize] = scalar;
        let start = self.body.text.len() as u32;
        let message = format!("the niche of `{}` is no value of it", self.name(written));
        self.body.text.extend(message.as_bytes());
        let trap = Expression::Trap { kind: TrapKind::Tag, start, end: self.body.text.len() as u32 };
        let trap = self.push_at(trap, noreturn, site);
        self.body.integers.push(niche.bits);
        let bits = self.body.integers.len() as u32 - 1;
        let refused = self.pattern_push(Pattern::Integer(bits), scalar);
        let refused = self.arm_of_patterns([refused, refused + 1], trap);
        let bound = self.payload_bind(scalar);
        let taken = self.pattern_push(Pattern::Bind(bound.local), scalar);
        let taken = self.arm_of_patterns([taken, taken + 1], bound.read);
        let arms = self.arms_push(vec![refused, taken]);
        self.push(Expression::Switch { scrutinee: number, arms }, scalar)
    }
}
