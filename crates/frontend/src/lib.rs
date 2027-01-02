//! Source to the checked program and compile time execution.

pub mod check;
pub mod check_ahead;
pub mod check_lowered;
pub mod completion;
pub mod constant;
pub mod constant_order;
pub mod database;
pub mod diagnostic;
pub mod editor;
pub mod exact;
pub mod expand;
pub mod format;
pub mod importers;
pub mod instances;
pub mod interpret;
pub mod lang;
pub mod laws;
pub mod layout;
pub mod loader;
mod meta;
pub mod outline;
pub mod precedence;
pub mod project;
pub mod query;
pub mod rename;
pub mod summary;
pub mod syntax;
