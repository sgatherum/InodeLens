//! Core `inodelens` library target enabling headless CLI usage, direct formal verification
//! (`cargo kani --no-default-features --lib`), property-based fuzzing (`proptest`), and
//! differential Rust ↔ Lean 4 oracle testing without compiling windowing/OpenGL crates.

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
#[cfg(feature = "gui")]
pub mod ui;
pub mod unused;
