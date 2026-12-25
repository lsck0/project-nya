//! The counters of LLVM's arena, `src/llvm_arena.cpp`, as one struct of named fields that the C++ side fills whole with
//! what each gained since its last call.
//! `build.rs` includes this file to tell the C++ compiler the struct's size, so that a counter added on one side only is
//! a compile error, and `src/llvm_arena.rs` includes it as its own. The fields stand in the order of the C++ list
//! `COUNTERS`, which a unit test of `src/llvm_arena.rs` holds by comparing the offset the C++ side reports for each name
//! with `offset_of!` here.

/// What each counter of the arena holds, or has gained. `parts` ran on a slice; `no_slice` found none and ran on the
/// system's allocator, which the gate wants 0; `foreign_frees` and `foreign_reallocs` are blocks asked for after their
/// part was over; `refused` is 1 once when `arena_enable` was refused, which only Rust sets.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArenaCounts {
    pub parts: u64,
    pub slices: u64,
    pub no_slice: u64,
    pub spilled_calls: u64,
    pub spilled_bytes: u64,
    pub foreign_frees: u64,
    pub foreign_reallocs: u64,
    pub peak_pages: u64,
    pub images: u64,
    pub image_bytes: u64,
    pub guards: u64,
    pub once_calls: u64,
    pub thread_exits: u64,
    pub refused: u64,
}
