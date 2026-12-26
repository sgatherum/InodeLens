# Lean 4 Formal Verification Suite (`InodeLensProofs`)

Machine-checked formal proofs (Lean `v4.16.0`, zero external dependencies, **zero `sorry`s**, **zero custom `axiom`s**) verifying the safety-critical and accounting-critical invariants of `InodeLens`.

## Verified Proof Modules & Rust Correspondence

| Lean 4 Module | Production Rust Module | Machine-Checked Guarantees |
| :--- | :--- | :--- |
| [`InodeLensProofs/Safety.lean`](InodeLensProofs/Safety.lean) | [`src/safety.rs`](../src/safety.rs) | • `isEqualOrUnder` forms a partial order (`refl`, `trans`, `antisymm`).<br>• Filesystem root (`/`) and volume mounts (`/Volumes/<disk>`, `/mnt/<disk>`) are unconditionally `Forbidden`.<br>• `forbiddenSubtrees` is **downward-closed** (`forbidden_subtree_downward_closed`) and **upward-closed** (`forbidden_subtree_upward_closed` — deleting or moving an ancestor of a protected tree like `~/.ssh` or `/System` is impossible).<br>• `forbiddenExactOrAncestors` protects essential user/system roots and every ancestor above them.<br>• `validateMove` rejects `Forbidden` sources/destinations and guarantees **cycle-freedom** (`validateMove_no_self_or_descendant_cycle`: `isEqualOrUnder dst src = false`). |
| [`InodeLensProofs/TreeAccounting.lean`](InodeLensProofs/TreeAccounting.lean) | [`src/model.rs`](../src/model.rs) | • Clamped signed ancestor delta propagation (`applyDelta`) never underflows below `0` and round-trips (`detach_then_attach_roundtrip`).<br>• Cross-volume `Move` and `Move & Leave Symlink` strictly conserve allocated bytes across the unified `Whole File System` tree (`cross_volume_relocation_conserves_used_bytes`).<br>• Unix symlinks left by `Move & Leave Symlink` add `0` allocated bytes (`move_with_symlink_equals_move_bytes`).<br>• Cross-volume free-space crediting/debiting conserves combined free space and preserves `free ≤ total` bounds (`cross_volume_relocation_conserves_free_space`).<br>• Folding tail files into `SmallFiles` buckets conserves directory byte totals (`fold_small_files_conserves_dir_bytes`). |
| [`InodeLensProofs/Deduplication.lean`](InodeLensProofs/Deduplication.lean) | [`src/scanner.rs`](../src/scanner.rs), [`src/dupes.rs`](../src/dupes.rs) | • **Single-Attribution Block Theorem** (`shared_extent_counted_exactly_once`): `k + 1` hardlinks or APFS clones sharing one `(dev, ino)` or `(dev, clone_id)` extent of `B` bytes contribute **exactly `B` bytes** total.<br>• **Zero Data-Loss Guarantee** (`keeper_never_selected`, `nonempty_group_always_keeps_copy`): Every non-empty duplicate group retains at least one unselected (`selected = false`) copy.<br>• **Creative Library Bundle Protection** (`locked_library_never_selected`): Copies inside `.photoslibrary`, `.fcpbundle`, `.logicx`, `.app`, etc. (`lockedInLibrary = true`) are never selected.<br>• **Zero-Gain Clone Protection** (`shared_clone_never_selected`): APFS clones/hardlinks sharing physical blocks with a kept copy are never auto-selected. |
| [`InodeLensProofs/UnusedConsolidation.lean`](InodeLensProofs/UnusedConsolidation.lean) | [`src/unused.rs`](../src/unused.rs) | • **Dormant Subtree Pruning Soundness** (`dormant_dir_implies_all_children_dormant`): If a directory's propagated `last_activity ≤ cutoff`, every child (including folded small-file buckets) has `activity ≤ cutoff`.<br>• **No Double-Counting Bound** (`consolidatedUnused_le_total`): Top-down subtree consolidation never reports more unused bytes than physically exist in the tree.<br>• **5-Bucket Age Partition Conservation** (`buildAgeBuckets_conserves_all_bytes`): The `< 30d`, `30–90d`, `90–180d`, `180–365d`, and `365d+` buckets sum to 100% of aged file bytes. |

## Running Verification Locally

```bash
./verify-proofs.sh
```

Or directly inside `proofs/` (on a local POSIX filesystem):

```bash
cd proofs
lake build
lake env lean --run Main.lean
```
