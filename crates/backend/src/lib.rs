//! nya IR to machine code, and C headers to interfaces.

pub mod bind;
pub mod c_import;
pub mod codegen_llvm;
pub mod codegen_spirv;
pub mod ir;
pub mod link;
pub mod lower;
mod trap_report;
