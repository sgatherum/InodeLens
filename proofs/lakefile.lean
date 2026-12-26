import Lake
open Lake DSL

package «inodelens-proofs» where
  version := v!"1.0.0"

@[default_target]
lean_lib «InodeLensProofs» where
  roots := #[`InodeLensProofs]
