//! Character literals, R-100. For a literal in a body:
//!
//! 1. `character_check` decodes its token, or says what is wrong with it.
//! 2. `character_into` gives the character the type its place wants, `char` where nothing gives one.
//! 3. `character_value` decides what a character is in that type: a `char`, an integer, or an error.
//!
//! An operator reads a character as an integer, `FoldValue::number`, so only a lone character comes here. A constant's
//! character is read by `SignatureReader::character_constant_read`, which asks `character_value` too.

use super::integers::{LiteralError, literal_value};
use super::{BodyChecker, Db, Type, View, prelude_broken, type_name};
use crate::database as queries;
use crate::diagnostic::{Code, FileId, Span};
use crate::exact::Number;
use crate::lang::{self, CharacterProblem, Integer, Scalar};
use crate::syntax::{NodeIndex, NodeKind};

impl BodyChecker<'_> {
    pub(super) fn character_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let span = self.view.token_span(node);
        match lang::character_decode(self.view.token_bytes(node)) {
            Ok(character) => self.character_into(character, span, expected),
            Err(problem) => {
                let (at, message) = character_problem_text(&problem, span);
                self.error(Code::LiteralInvalid, message.to_owned(), at, "here");
                self.error_expression()
            }
        }
    }

    /// A character that stands at `span`, a literal's or a constant's, into the type its place wants, or `char`.
    pub(super) fn character_into(&mut self, character: char, span: Span, expected: Option<Type>) -> u32 {
        let Some(target) = expected.or(self.character_type()) else { return self.character_type_missing(span) };
        if target.is_error() {
            return self.error_expression();
        }
        match character_value(self.db, character, target) {
            Ok(CharacterValue::Character) => self.character_push(character, target),
            Ok(CharacterValue::Integer(value)) => self.integer_push(value, target, span),
            Err(error) => {
                self.body.diagnostics.extend(error.diagnostic(span));
                self.error_expression()
            }
        }
    }

    /// `char`, which `language/core.nl` declares.
    pub(super) fn character_type(&self) -> Option<Type> {
        queries::language_item(self.db, "char").map(|character| Type::named(self.db, character))
    }

    fn character_type_missing(&mut self, span: Span) -> u32 {
        if !prelude_broken(self.db) {
            let message = "a character literal is a `char`, and `language/core.nl` marks no `@lang(.char)`".to_owned();
            self.error(Code::LanguageItemInvalid, message, span, "a character literal");
        }
        self.error_expression()
    }

    /// The struct `character_type` whose one field holds the character's scalar value.
    fn character_push(&mut self, character: char, character_type: Type) -> u32 {
        let scalar_value = self.literal_push(u128::from(u32::from(character)), Type::scalar(Scalar::U32));
        self.struct_push(vec![0, scalar_value], character_type)
    }
}

/// What a character is in the type its place gives it: a `char`, or its scalar value in an integer type.
pub(super) enum CharacterValue {
    Character,
    Integer(Integer),
}

/// `character` as a value of `target`: a `char`, or an integer type that holds its scalar value, a `u8` only an ASCII
/// character.
pub(super) fn character_value(db: Db<'_>, character: char, target: Type) -> Result<CharacterValue, LiteralError> {
    if target.is_character(db) {
        return Ok(CharacterValue::Character);
    }
    let written = lang::character_written(character);
    let scalar_value = u32::from(character);
    let message = format!("expected `{}`, found a character literal", type_name(db, target));
    let label = "a character";
    if target.is_float() {
        return Err(LiteralError::OfOtherKind { message, label, replacement: format!("{scalar_value}.0") });
    }
    let Some(scalar) = target.as_number(db).filter(|scalar| scalar.is_integer()) else {
        return Err(LiteralError::Refused(Code::TypeMismatch, message, label));
    };
    if scalar == Scalar::U8 && !character.is_ascii() {
        let message = format!("`{written}` is no ASCII character, and a `u8` takes no other");
        return Err(LiteralError::Refused(Code::LiteralInvalid, message, "past `'\\x7F'`"));
    }
    let value = Integer::positive(u128::from(scalar_value));
    literal_value(&Number::of_integer(value), &written, scalar)?;
    Ok(CharacterValue::Integer(value))
}

/// Where a character literal at `span` goes wrong, and why.
pub(super) fn character_problem_text(problem: &CharacterProblem, span: Span) -> (Span, &'static str) {
    let (offset, length, message) = match *problem {
        CharacterProblem::Empty => return (span, "a character literal holds one character"),
        CharacterProblem::SeveralCharacters => {
            return (span, "a character literal holds one Unicode scalar value; a text is a string, `\"...\"`");
        }
        CharacterProblem::UnknownEscape(offset, length) => (
            offset,
            length,
            "no escape of a character: `\\n`, `\\t`, `\\0`, `\\\\`, `\\\"`, `\\'`, `\\x00` to `\\x7F` and `\\u{...}`",
        ),
        CharacterProblem::PastAscii(offset, length) => {
            (offset, length, "`\\x` takes two hexadecimal digits up to `7F`; past it write `\\u{...}`")
        }
        CharacterProblem::InvalidScalar(offset, length) => {
            (offset, length, "`\\u{...}` takes a Unicode scalar value, never U+D800 to U+DFFF nor past U+10FFFF")
        }
        CharacterProblem::InvalidUtf8(offset) => (offset, 1, "a character literal is valid UTF-8"),
    };
    (Span::new(FileId(0), span.start + offset, span.start + offset + length), message)
}

/// The character literal `value` is, in any parentheses.
pub(super) fn character_literal(view: &View<'_>, value: NodeIndex) -> Option<NodeIndex> {
    if view.kind(value) == NodeKind::Paren {
        return character_literal(view, view.slot(value, 0)?);
    }
    (view.kind(value) == NodeKind::Character).then_some(value)
}
