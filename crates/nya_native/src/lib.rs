//! The one crate where `unsafe` is allowed, COMPILER_SPEC, Source layout, each part behind a feature of its own: the
//! safe LLVM facade, `llvm`, the clang facade, `clang`, the crash funnel's signal handler, `signal`, and the grammar's
//! compiled parser, `tree_sitter`, so a fuzz build that reaches no backend builds without LLVM. The compiler's memory,
//! `memory`, and the table of targets, `target`, stand behind none.

#[cfg(feature = "clang")]
pub mod c_abi;
#[cfg(feature = "clang")]
pub mod clang;
pub mod memory;
pub mod meter;
#[cfg(test)]
#[path = "../../../tests/process.rs"]
#[allow(dead_code, reason = "these tests start their processes themselves, not through `cli::run`")]
mod process;
pub mod reserve;
pub mod target;

#[cfg(feature = "llvm")]
mod llvm;
#[cfg(feature = "llvm")]
mod llvm_arena;
#[cfg(feature = "signal")]
mod signal;

#[cfg(feature = "llvm")]
pub use llvm::*;
#[cfg(feature = "llvm")]
pub use llvm_arena::{
    ArenaCounts, ArenaPart, ArenaSettings, SLICES_PER_THREAD, arena_counters_take, arena_enable, arena_is_refused,
    arena_prepare, arena_prepared_enable,
};
#[cfg(feature = "signal")]
pub use signal::*;

/// The tree-sitter grammar of R-007, generated and compiled by `build.rs`, as a language a `tree_sitter::Parser` takes.
#[cfg(feature = "tree_sitter")]
pub fn tree_sitter_language() -> tree_sitter::Language {
    unsafe extern "C" {
        fn tree_sitter_nya() -> *const ();
    }
    // SAFETY: `tree_sitter_nya` is the language function the tree-sitter CLI generated into the `parser.c` that
    // `build.rs` compiled into this crate, which is what `from_raw` asks for.
    let language = unsafe { tree_sitter_language::LanguageFn::from_raw(tree_sitter_nya) };
    tree_sitter::Language::new(language)
}
