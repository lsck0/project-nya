//! `operand!` and `operand?`, R-036; and the success that the end of a `Result(void, E)` function returns, R-035.
//!
//! 1. `postfix_expression_check` checks the operand. One inside an operator chain is checked by the chain, which starts
//!    at step 2.
//! 2. `postfix_operator_call` calls the function that the operand's type attaches for the operator, `Result.(_!)`.
//! 3. `branch_switch_build` turns the `Branch` it returns into a `switch`: `.proceed` gives the expression its value,
//!    `.stop` returns from the function, or fails the build where a constant's value holds the operator.
//! 4. `failure_return_value` builds what is returned, `from_residual` of the function's return type over what `.stop`
//!    carries.
//!
//! `success_return_at_end` stands apart: the function's own block calls it.
//!
//! The checker knows only `Branch`: what `!` and `?` do with a failure is `language/core`'s.

use super::calls::Receiver;
use super::generics::{Members, members_of};
use super::types::type_name;
use super::union_conversions::{implicit_variants, is_error_of_result};
use super::{Arm, Block, BodyChecker, Db, Expression, Statement, Type, VariantSignature};
use crate::database::{self as queries, name_text};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::lang::TrapKind;
use crate::syntax::NodeIndex;

/// The variants of `Branch`, whose order the language item's row fixes.
const BRANCH_PROCEED: u32 = 0;
const BRANCH_STOP: u32 = 1;

/// The types a `Branch` is written over.
#[derive(Clone, Copy)]
struct BranchTypes {
    /// What `.proceed` carries.
    value: Type,
    /// What `.stop` carries.
    residual: Type,
}

impl BodyChecker<'_> {
    pub(super) fn postfix_expression_check(&mut self, node: NodeIndex) -> u32 {
        let (Some(operand), Some(operator)) = (self.view.slot(node, 0), self.view.slot(node, 1)) else {
            return self.error_expression();
        };
        let receiver = self.receiver_reach(operand, false);
        self.postfix_operator_call(receiver, operator)
    }

    /// The operator over an operand that is checked already.
    pub(super) fn postfix_operator_call(&mut self, operand: Receiver, operator: NodeIndex) -> u32 {
        let function_name = format!("_{}", self.view.token_text(operator));
        let span = self.view.token_span(operator);
        let result = self.attached_call(&function_name, operand, &[], false, span, span.start);
        let Some(branch_types) = self.branch_types(self.type_of(result)) else { return result };
        if self.deferred_from.is_some() {
            self.deferred_leave_error(operator);
            return self.error_expression();
        }
        self.rows_unwritten(|checker| checker.branch_switch_build(result, branch_types, operand.node, operator))
    }

    /// `None` for any type but a `Branch`.
    /// Whether a type is a `Branch`.
    pub(super) fn is_branch(&self, result_type: Type) -> bool {
        self.branch_types(result_type).is_some()
    }

    fn branch_types(&self, result_type: Type) -> Option<BranchTypes> {
        let (declaration, arguments) = result_type.as_declared(self.db)?;
        if queries::language_item(self.db, "branch") != Some(declaration) {
            return None;
        }
        let [value, residual] = arguments.to_vec(self.db)[..] else { return None };
        Some(BranchTypes { value, residual })
    }

    /// The `switch` over the `Branch`, whose value is what `.proceed` carries. An arm whose payload has no value is left
    /// out: nothing reaches it, R-215.
    fn branch_switch_build(
        &mut self,
        branch: u32,
        branch_types: BranchTypes,
        operand: NodeIndex,
        operator: NodeIndex,
    ) -> u32 {
        let branch_type = self.type_of(branch);
        let mut arms = Vec::with_capacity(2);
        if !self.type_has_no_value(branch_types.value) {
            let value = self.payload_bind(branch_types.value);
            arms.push(self.arm_giving_value(branch_type, BRANCH_PROCEED, Some(value), value.read));
        }
        if !self.type_has_no_value(branch_types.residual) {
            let stop_arm = if self.in_constant && self.default_open.is_none() {
                self.build_failing_arm(branch_type, operator)
            } else {
                self.stop_arm_build(branch_type, branch_types.residual, operand, operator)
            };
            let Some(stop_arm) = stop_arm else {
                return self.error_expression();
            };
            arms.push(stop_arm);
        }
        let arms = self.arms_push(arms);
        let switch = Expression::Switch { scrutinee: branch, arms };
        self.push_at(switch, branch_types.value, self.view.start(operator))
    }

    /// `case .stop(_)` in a constant's value, which no function returns from: a trap at the operator, so its evaluation
    /// fails the build with the calls that led there, R-036.
    fn build_failing_arm(&mut self, branch_type: Type, operator: NodeIndex) -> Option<Arm> {
        let noreturn = self.noreturn()?;
        let end = self.body.text.len() as u32;
        let trap = Expression::Trap { kind: TrapKind::Assert, start: end, end };
        let trap = self.push_at(trap, noreturn, self.view.start(operator));
        Some(self.arm_giving_value(branch_type, BRANCH_STOP, None, trap))
    }

    /// `case .stop(residual): { return from_residual(residual); };`. The `return` row runs the deferred statements after
    /// it has the value, R-056.
    fn stop_arm_build(
        &mut self,
        branch_type: Type,
        residual_type: Type,
        operand: NodeIndex,
        operator: NodeIndex,
    ) -> Option<Arm> {
        let residual = self.payload_bind(residual_type);
        let returned = self.failure_return_value(residual.read, operand, operator)?;
        let start = self.body.statements.len() as u32;
        self.body.statements.push(Statement::Return(Some(returned)));
        let returning = Block { statements: [start, start + 1], value: None };
        Some(self.arm_over_block(branch_type, BRANCH_STOP, Some(residual), returning))
    }

    /// The value of the function's return type for a residual, `None` with one error at the operator when that type
    /// does not accept it, R-236.
    fn failure_return_value(&mut self, residual: u32, operand: NodeIndex, operator: NodeIndex) -> Option<u32> {
        let residual_type = self.type_of(residual);
        if self.default_open.is_some() && !residual_type.is_error() {
            let message = format!(
                "on a failure `{}` returns from a function, and a field's default stands in none",
                self.view.token_text(operator)
            );
            self.error(Code::ReturnInvalid, message, self.view.token_span(operator), "in a field's default");
            return None;
        }
        if self.result.is_error() || residual_type.is_error() {
            return None;
        }
        let span = self.view.token_span(operator);
        let Some(returned) = self.residual_convert_call(residual, operand, span) else {
            self.residual_not_accepted_report(residual_type, operator);
            return None;
        };
        let returned_type = self.type_of(returned);
        if returned_type.is_error() {
            return None;
        }
        if !self.conversions.converts(self.db, returned_type, self.result) {
            self.residual_not_accepted_report(residual_type, operator);
            return None;
        }
        self.coerce_at(returned, span, self.result);
        Some(returned)
    }

    /// Names the errors that the function's `Result` does not list, R-253, or the return type that takes no such
    /// failure.
    fn residual_not_accepted_report(&mut self, residual_type: Type, operator: NodeIndex) {
        let symbol = self.view.token_text(operator);
        let span = self.view.token_span(operator);
        let return_name = self.name(self.result);
        let residual_name = self.name(residual_type);
        let unlisted = self.errors_not_listed(residual_type);
        if unlisted.is_empty() {
            let message = format!(
                "on a failure this `{symbol}` returns from the function with `{residual_name}`, which `{return_name}` \
                 does not accept"
            );
            self.error(Code::ReturnInvalid, message, span, "returns early");
            return;
        }
        let message =
            format!("this `{symbol}` returns an error `{return_name}` does not list: {}", unlisted.join(", "));
        let error = Diagnostic::error(Code::ReturnInvalid, message)
            .with_primary(span, format!("may return a `{residual_name}`"))
            .with_help("list it in the function's errors, or handle it in a `switch`");
        self.body.diagnostics.push(error);
    }

    /// The variants of a residual that the error of the function's `Result` lacks, as text; none when the function
    /// returns no `Result`.
    fn errors_not_listed(&self, residual_type: Type) -> Vec<String> {
        let Members::Variants(return_variants) = members_of(self.db, self.result) else { return Vec::new() };
        let error = return_variants.iter().find(|variant| is_error_of_result(self.db, self.result, variant));
        let Some(error_type) = error.and_then(|variant| variant.payload) else { return Vec::new() };
        let Members::Variants(listed_errors) = members_of(self.db, error_type) else { return Vec::new() };
        let Members::Variants(residual_errors) = members_of(self.db, residual_type) else { return Vec::new() };
        let mut unlisted = Vec::new();
        for error in &residual_errors {
            let name = name_text(self.db, error.name);
            let Some(listed) = listed_errors.iter().find(|listed| listed.name == error.name) else {
                unlisted.push(format!("`{name}`"));
                continue;
            };
            if listed.payload != error.payload {
                let (returned, taken) = (payload_text(self.db, error), payload_text(self.db, listed));
                unlisted.push(format!("`{name}` with {returned}, listed with {taken}"));
            }
        }
        unlisted
    }

    /// Whether the function returns a type with an `@implicit` variant over `void`, as `Result(void, E)`.
    pub(super) fn success_is_void(&self) -> bool {
        let Some(void) = self.void() else { return false };
        implicit_variants(self.db, self.result).iter().any(|variant| variant.payload == void)
    }

    /// Ends a function whose body reaches its end with the return of its `@implicit` variant over `void`, the success
    /// of a `Result(void, E)`; `false` when its return type has none. `end` is where the body ends.
    pub(super) fn success_return_at_end(&mut self, function_block: u32, end: Span) -> bool {
        let Some(void) = self.void().filter(|_| self.success_is_void()) else { return false };
        let success = self.struct_push(Vec::new(), void);
        self.coerce_at(success, end, self.result);
        let block = &mut self.body.blocks[function_block as usize];
        assert_eq!(block.statements[1] as usize, self.body.statements.len(), "the function's own block is the last");
        block.statements[1] += 1;
        self.body.statements.push(Statement::Return(Some(success)));
        self.rows_extra.statements += 1;
        true
    }
}

fn payload_text(db: Db<'_>, variant: &VariantSignature) -> String {
    match variant.payload {
        Some(payload) => format!("a `{}`", type_name(db, payload)),
        None => "nothing".to_owned(),
    }
}
