# Lean 4 Formal Verification Suite (`InodeLensProofs`)

Machine-checked formal proofs (`leanprover/lean4:v4.16.0`, zero external dependencies, **zero `sorry`s**, **zero custom `axiom`s**) verifying the safety-critical and accounting-critical invariants of `InodeLens`—and embedded directly inside the `InodeLens` desktop application (`✓ Proofs` tab) and CLI (`inodelens proofs`).

![InodeLens Embedded Lean 4 Formal Proofs Workspace](../docs/screenshots/09-lean4-formal-proofs.png)

---

## Advantages of Lean 4 Proofing in a Storage Manager

Most disk utilities only draw charts—a **storage manager** actually moves, links, and deletes gigabytes of real files. Normal software tests only check a handful of example folders; **Lean 4 mathematically proves the safety rules hold for *every* possible file, folder depth, and drive setup**:

1. **You Can't Delete Critical System Files—Even Indirectly**
   - Basic blocklists stop you from deleting `/System` or `~/.ssh` directly, but bugs can slip through if someone selects a *parent* folder sitting above a protected folder, or tries to move a folder inside itself (causing an infinite copy loop). `Safety.lean` proves that protected folders—and every parent folder above them, plus `/` and mounted `/Volumes/*` drives—are always blocked, and moving a folder into itself is impossible.

2. **Disk Sizes & Free-Space Numbers Always Add Up**
   - Storage apps often show wrong numbers when files share disk space (macOS APFS clones and hardlinks), change size mid-scan, or move to another drive without rescanning. `TreeAccounting.lean` and `Deduplication.lean` prove shared files are counted only once, counters never glitch into negative or inflated sizes, and moving folders across drives (with or without leaving a symlink) updates used and free space accurately on both drives.

3. **Duplicate Cleanup Never Deletes Your Last Copy**
   - A bug in duplicate auto-selection could accidentally mark *every* copy of an important file for deletion, corrupt macOS app libraries (`.photoslibrary`, `.fcpbundle`, `.logicx`, `.app`), or delete APFS clones that free `0 B` on disk. `Deduplication.lean` proves at least one copy in every duplicate group is always kept safe, files inside app libraries stay locked, and zero-savings clones are skipped.

4. **Unused Space Totals Are Never Double-Counted**
   - If a cleanup tool lists both an old project folder *and* the files inside it, it exaggerates how much space you will actually get back. `UnusedConsolidation.lean` proves that when a folder is marked unused, every file inside it truly hasn't been touched, parent and child folders are never counted twice, and the 5-part Storage Age bar accounts for 100% of your files.

5. **Checked Automatically on Every Update—and Built Into the App**
   - Every code change is automatically checked on GitHub by Lean 4, AWS Kani, and 1,700+ randomized tests—with zero unproven shortcuts (`sorry` or custom `axiom`) allowed.
   - All proof modules (**34 proofs & verification harnesses**) are embedded directly inside `InodeLens` (`src/proofs.rs`), so anyone can browse them in the **`◈ Proofs`** GUI tab, run the sub-millisecond **Live Invariant Audit**, or run a local Lean 4 kernel check via `inodelens proofs --verify`.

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
