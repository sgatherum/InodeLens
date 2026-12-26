//! Core `inodelens` library target enabling direct formal verification (`#[cfg(kani)]`),
//! property-based fuzzing (`proptest`), and differential Rust ↔ Lean 4 oracle testing.

pub mod actions;
pub mod cli;
pub mod dupes;
pub mod explain;
#[cfg(kani)]
mod kani_proofs;
pub mod model;
pub mod platform;
pub mod proofs;
pub mod reclaim;
pub mod safety;
pub mod scanner;
pub mod ui;
pub mod unused;
