# Lean 4 Formal Verification Suite (`InodeLensProofs`)

Machine-checked formal proofs (`leanprover/lean4:v4.16.0`, zero external dependencies, **zero `sorry`s**, **zero custom `axiom`s**) verifying the safety-critical and accounting-critical invariants of `InodeLens`—and embedded directly inside the `InodeLens` desktop application (`✓ Proofs` tab) and CLI (`inodelens proofs`).

![InodeLens Embedded Lean 4 Formal Proofs Workspace](../docs/screenshots/09-lean4-formal-proofs.png)

---

## Why Formal Proofs Matter in a Storage Analyzer & Manager

A storage manager performs **irreversible or cross-volume filesystem mutations** (permanent deletion, OS Trash moves, multi-gigabyte cross-drive relocations, symlink replacement, and duplicate removal). Unit tests check only a handful of concrete examples; **Lean 4 formal verification proves invariants universally across all possible inputs**:

1. **Universal Ancestor & Subtree Protection (Eliminating Catastrophic Deletion Bugs)**
   - *Risk in traditional disk tools*: Guardrail lists often check whether a path starts with `/System` or `~/.ssh`, while forgetting **upward ancestor closure**—allowing a user to accidentally delete or relocate a parent directory that *contains* a protected credential store, or enter an infinite self-copy loop when moving a folder into one of its own subfolders.
   - *Lean 4 Advantage*: `Safety.lean` proves across **all** normalized segmented paths (`∀ policy p f`) that protected subtrees are both **downward-closed** (`forbidden_subtree_downward_closed`) and **upward-closed** (`forbidden_subtree_upward_closed`), `/` and `/Volumes/<disk>` roots are unconditionally `Forbidden`, and every approved move is strictly **cycle-free** (`validateMove_no_self_or_descendant_cycle`).

2. **Mathematically Exact Byte & Free-Space Accounting (Zero Phantom or Negative Space)**
   - *Risk in traditional disk tools*: Unsigned integer underflows when files shrink/disappear mid-scan, double-counting hardlinks or APFS `clonefile` copy-on-write extents, or failing to reconcile volume free space after live moves make storage charts drift out of sync with reality.
   - *Lean 4 Advantage*: `TreeAccounting.lean` and `Deduplication.lean` prove clamped non-negative delta propagation (`applyDelta_sub_clamped`), exact detach/re-attach round-trips (`detach_then_attach_roundtrip`), **single-attribution sizing** for hardlinks and APFS clones (`shared_extent_counted_exactly_once`: `k + 1` links to an extent of `B` bytes count as `B`, never `(k + 1) * B`), and **strict byte & free-space conservation** across cross-volume `Move` and `Move & Leave Symlink` operations (`0 B` symlink overhead).

3. **Zero Data-Loss Duplicate Cleanup & Creative Library Integrity**
   - *Risk in traditional duplicate cleaners*: Auto-selection rules can accidentally mark *every* copy in a group for deletion, corrupt database-backed macOS creative bundles (`.photoslibrary`, `.fcpbundle`, `.logicx`, `.app`) by deleting internal assets, or delete APFS clones that free `0 B` of physical disk space.
   - *Lean 4 Advantage*: `Deduplication.lean` proves `keeper_never_selected` and `nonempty_group_always_keeps_copy` (at least one copy in every non-empty duplicate group is guaranteed to remain unselected), `locked_library_never_selected` (bundle-locked files are never selected), and `shared_clone_never_selected` (zero-gain APFS clones are never auto-selected).

4. **Sound `O(1)` Dormant Subtree Pruning & Non-Overlapping Unused Totals**
   - *Risk in stale-file finders*: Reporting both a dormant parent folder *and* the files inside it inflates "reclaimable unused space" past the actual capacity of the disk, while naive pruning can miss a recently edited deep file inside a folded small-file bucket.
   - *Lean 4 Advantage*: `UnusedConsolidation.lean` proves `dormant_dir_implies_all_children_dormant` (upward `max`-timestamp propagation makes `dir.last_activity ≤ cutoff` a sound certificate over all descendants, including folded buckets), `consolidatedUnused_le_total` (top-down consolidation never double-counts bytes), and `buildAgeBuckets_conserves_all_bytes` (the 5-segment Storage Age Bar partitions 100% of aged storage bytes).

5. **Compile-Time Regression Gate & Zero-Trust Self-Auditing Binary**
   - Every commit runs `./verify-proofs.sh` in GitHub Actions CI, rejecting any `sorry` placeholder or custom `axiom` declaration before invoking the Lean 4 kernel (`lake build`).
   - All 4 `.lean` modules (**28 theorems**) are embedded directly inside `InodeLens` (`src/proofs.rs`), allowing anyone to inspect the proofs in the **`✓ Proofs`** GUI tab, run the sub-millisecond **Live Rust Invariant Self-Audit**, or invoke a local Lean 4 kernel via `inodelens proofs --verify`.

---

## Verified Proof Modules & Rust Correspondence (28 Theorems)

| Lean 4 Module | Production Rust Module | Machine-Checked Theorems |
| :--- | :--- | :--- |
| [`InodeLensProofs/Safety.lean`](InodeLensProofs/Safety.lean) *(12 theorems)* | [`src/safety.rs`](../src/safety.rs) | `isEqualOrUnder_refl`, `isEqualOrUnder_trans`, `isEqualOrUnder_antisymm`, `root_always_forbidden`, `volumes_mount_always_forbidden`, `mnt_mount_always_forbidden`, `forbidden_subtree_downward_closed`, `forbidden_subtree_upward_closed`, `essential_dir_ancestor_protected`, `validateMove_rejects_forbidden_src`, `validateMove_no_self_or_descendant_cycle`, `validateMove_rejects_forbidden_dest`, `validateMove_verdict_not_forbidden` |
| [`InodeLensProofs/TreeAccounting.lean`](InodeLensProofs/TreeAccounting.lean) *(8 theorems)* | [`src/model.rs`](../src/model.rs) | `applyDelta_add`, `applyDelta_sub_exact`, `applyDelta_sub_clamped`, `detach_then_attach_roundtrip`, `move_with_symlink_equals_move_bytes`, `cross_volume_relocation_conserves_used_bytes`, `cross_volume_relocation_conserves_free_space`, `fold_small_files_conserves_dir_bytes` |
| [`InodeLensProofs/Deduplication.lean`](InodeLensProofs/Deduplication.lean) *(5 theorems)* | [`src/scanner.rs`](../src/scanner.rs), [`src/dupes.rs`](../src/dupes.rs) | `shared_extent_counted_exactly_once`, `markGroup_length`, `keeper_never_selected`, `nonempty_group_always_keeps_copy`, `locked_library_never_selected`, `shared_clone_never_selected` |
| [`InodeLensProofs/UnusedConsolidation.lean`](InodeLensProofs/UnusedConsolidation.lean) *(3 theorems)* | [`src/unused.rs`](../src/unused.rs) | `dormant_dir_implies_all_children_dormant`, `consolidatedUnused_le_total`, `buildAgeBuckets_conserves_all_bytes` |
| [`src/kani_proofs.rs`](../src/kani_proofs.rs) *(5 AWS Kani harnesses)* | [`src/platform.rs`](../src/platform.rs), [`src/model.rs`](../src/model.rs), [`src/dupes.rs`](../src/dupes.rs), [`src/safety.rs`](../src/safety.rs) | `kani_getattrlistbulk_parser_panic_free`, `kani_tree_propagate_delta_total_and_exact`, `kani_cross_volume_relocation_conserves_bytes_and_free_space`, `kani_duplicate_apply_strategy_zero_data_loss`, `kani_normalize_path_idempotent_and_no_root_escape` |
| [`proofs/Oracle.lean`](Oracle.lean) + [`tests/differential_lean_oracle.rs`](../tests/differential_lean_oracle.rs) | Full Core Crate (`inodelens`) | 1,280 `proptest` randomized fuzzing cases + 447-query live Differential Rust ↔ Lean 4 Oracle equivalence lock |

---

## Verifying Proofs (GUI, CLI & Standalone Lake)

```bash
# 1. From the compiled InodeLens binary (lists all 28 theorems + runs live Rust invariant audit)
./bin/inodelens proofs

# 2. Invoke local Lean 4 kernel directly against the binary's embedded .lean sources
./bin/inodelens proofs --verify

# 3. Print any embedded Lean 4 proof module directly from the binary
./bin/inodelens proofs --source safety   # safety | tree | dupes | unused

# 4. Run standalone CI / repository proof verification script
./verify-proofs.sh
```
