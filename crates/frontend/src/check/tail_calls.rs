//! The calls of a function to itself that may take its frame, R-390. In: a checked body. Out: the rows of those calls,
//! which the interpreter and the lowering both read, so that the two use the same stack.
//!
//! 1. `self_tail_calls_find` finds the calls of the function itself that a `return` gives.
//! 2. `frame_is_passed` tells those whose arguments point into the frame, which keep it.
//!
//! What a `defer` holds back is each executor's to ask, where it reaches the `return`.

use super::dead_arms::{Row, RowWalk};
use super::{CheckedBody, Expression, Place, Statement};
use crate::database::Instance;

/// The expressions of the body of `own` that call it in the operand of a `return` and pass no address of its frame, in
/// order.
pub(super) fn self_tail_calls_find(body: &CheckedBody, own: Instance) -> Vec<u32> {
    let mut found = Vec::new();
    let mut walk = None;
    for &statement in &body.statements {
        let Statement::Return(Some(value)) = statement else { continue };
        let Some(arguments) = self_call_arguments(body, own, value) else { continue };
        if !frame_is_passed(body, arguments, walk.get_or_insert_with(|| RowWalk::new(body))) {
            found.push(value);
        }
    }
    found.sort_unstable();
    found
}

/// The arguments of `expression` where it calls `own` and nothing converts what the call gives.
fn self_call_arguments(body: &CheckedBody, own: Instance, expression: u32) -> Option<&[u32]> {
    let index = expression as usize;
    let Expression::Call { callee, arguments } = body.expressions[index] else { return None };
    // An arm that never runs may name a callee that is not kept.
    let is_own = body.callees.get(callee as usize) == Some(&own);
    (is_own && body.types[index] == body.converted[index]).then(|| body.list(arguments))
}

/// Whether an argument takes the address of a local or of a value that the frame holds.
fn frame_is_passed(body: &CheckedBody, arguments: &[u32], walk: &mut RowWalk<'_>) -> bool {
    walk.restart(arguments.iter().copied().map(Row::Expression));
    walk.any(|row| {
        let Row::Expression(expression) = row else { return false };
        let Expression::Address(place) = body.expressions[expression as usize] else { return false };
        matches!(body.place_root(place), Place::Local(_) | Place::Value(_))
    })
}
