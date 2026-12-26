/-!
# Formal Verification of `FileTree` Byte Accounting & Live Cross-Volume Relocation (`src/model.rs`)

Models:
1. Non-negative ancestor delta propagation (`FileTree::propagate_delta`),
2. Subtree detach and attach operations (`FileTree::detach_node`, `FileTree::add_child_propagated`),
3. Cross-volume relocation with optional Unix symlink creation (`FileTree::apply_relocation`),
4. Volume free-space crediting/debiting and `SmallFiles` bucket expansion conservation.

Proves:
- Propagated sizes never underflow below `0`.
- Detaching and re-attaching a subtree of size `sz ≤ parentSize` is exact.
- Cross-volume `Move` and `Move & Leave Symlink` strictly conserve total allocated bytes across the
  unified `Whole File System` tree (`srcUsed' + dstUsed' = srcUsed + dstUsed`).
- Symlink creation at the original path contributes `0` allocated bytes.
- Volume free-space crediting on source and debiting on destination preserves capacity bounds
  (`free ≤ total`) and strictly conserves combined free space across volumes.
-/

namespace InodeLensProofs.TreeAccounting

/-- Mirrors saturating/clamped integer delta propagation in `FileTree::propagate_delta`:
    `(size as i128 + delta as i128).max(0) as u64`. -/
def applyDelta (cur : Nat) (delta : Int) : Nat :=
  Int.toNat (max 0 ((cur : Int) + delta))

/-- Propagates a signed byte delta up a chain of ancestor node sizes. -/
def propagateAncestors (ancestors : List Nat) (delta : Int) : List Nat :=
  ancestors.map (fun sz => applyDelta sz delta)

/--Allocated bytes of a newly left Unix symlink (`NodeKind::Symlink`). -/
def symlinkAllocatedBytes : Nat := 0

structure DualVolumeState where
  srcUsed : Nat
  srcFree : Nat
  srcTotal : Nat
  dstUsed : Nat
  dstFree : Nat
  dstTotal : Nat
  deriving DecidableEq, Repr

/-- Mirrors `FileTree::apply_relocation` across two volumes (with or without leaving a symlink). -/
def relocateAcrossVolumes (st : DualVolumeState) (movedBytes : Nat) (leaveSymlink : Bool) : DualVolumeState :=
  let symExtra := if leaveSymlink then symlinkAllocatedBytes else 0
  {
    srcUsed := (st.srcUsed - movedBytes) + symExtra
    srcFree := min st.srcTotal (st.srcFree + movedBytes)
    srcTotal := st.srcTotal
    dstUsed := st.dstUsed + movedBytes
    dstFree := st.dstFree - movedBytes
    dstTotal := st.dstTotal
  }

-- ============================================================================
-- Theorems
-- ============================================================================

/-- Theorem: `applyDelta` is exact addition for non-negative deltas. -/
theorem applyDelta_add (cur addBytes : Nat) :
    applyDelta cur (addBytes : Int) = cur + addBytes := by
  unfold applyDelta
  omega

/-- Theorem: `applyDelta` is exact subtraction whenever `removed ≤ cur`. -/
theorem applyDelta_sub_exact (cur removed : Nat) (hle : removed ≤ cur) :
    applyDelta cur (-(removed : Int)) = cur - removed := by
  unfold applyDelta
  omega

/-- Theorem: `applyDelta` clamps safely to `0` if `removed > cur` (never wraps around like unsigned underflow). -/
theorem applyDelta_sub_clamped (cur removed : Nat) (hgt : cur < removed) :
    applyDelta cur (-(removed : Int)) = 0 := by
  unfold applyDelta
  omega

/-- Theorem: Detaching a child of `sz ≤ ancestorSize` and propagating `+sz` back restores the exact ancestor chain. -/
theorem detach_then_attach_roundtrip (ancestors : List Nat) (sz : Nat)
    (hvalid : ∀ a ∈ ancestors, sz ≤ a) :
    propagateAncestors (propagateAncestors ancestors (-(sz : Int))) (sz : Int) = ancestors := by
  induction ancestors with
  | nil => rfl
  | cons a rest ih =>
      have ha : sz ≤ a := hvalid a (by simp)
      have hrest : ∀ x ∈ rest, sz ≤ x := fun x hx => hvalid x (by simp [hx])
      simp only [propagateAncestors, List.map]
      rw [applyDelta_sub_exact a sz ha, applyDelta_add (a - sz) sz]
      have hrestore : a - sz + sz = a := by omega
      rw [hrestore]
      congr 1
      exact ih hrest

/-- Theorem: Leaving a symlink during `Move & Leave Symlink` adds zero physical bytes to the source volume. -/
theorem move_with_symlink_equals_move_bytes (st : DualVolumeState) (movedBytes : Nat) :
    (relocateAcrossVolumes st movedBytes true).srcUsed =
    (relocateAcrossVolumes st movedBytes false).srcUsed := by
  simp [relocateAcrossVolumes, symlinkAllocatedBytes]

/-- Theorem (Whole-Filesystem Byte Conservation): Relocating `movedBytes ≤ st.srcUsed` from source
    volume to destination volume (with or without leaving a symlink) strictly conserves total
    allocated bytes across the unified `Whole File System` root. -/
theorem cross_volume_relocation_conserves_used_bytes
    (st : DualVolumeState) (movedBytes : Nat) (leaveSymlink : Bool)
    (hsrc : movedBytes ≤ st.srcUsed) :
    let st' := relocateAcrossVolumes st movedBytes leaveSymlink
    st'.srcUsed + st'.dstUsed = st.srcUsed + st.dstUsed := by
  cases leaveSymlink <;> simp [relocateAcrossVolumes, symlinkAllocatedBytes] <;> omega

/-- Theorem (Cross-Volume Free-Space Conservation & Capacity Safety):
    When `st.srcFree + movedBytes ≤ st.srcTotal` and `movedBytes ≤ st.dstFree ≤ st.dstTotal`,
    relocating `movedBytes` preserves `free ≤ total` on both volumes and conserves combined free space. -/
theorem cross_volume_relocation_conserves_free_space
    (st : DualVolumeState) (movedBytes : Nat) (leaveSymlink : Bool)
    (hsrcCap : st.srcFree + movedBytes ≤ st.srcTotal)
    (hdstAvail : movedBytes ≤ st.dstFree)
    (hdstCap : st.dstFree ≤ st.dstTotal) :
    let st' := relocateAcrossVolumes st movedBytes leaveSymlink
    st'.srcFree + st'.dstFree = st.srcFree + st.dstFree ∧
    st'.srcFree ≤ st'.srcTotal ∧
    st'.dstFree ≤ st'.dstTotal := by
  simp [relocateAcrossVolumes]
  omega

/-- Theorem (SmallFiles Fold/Expand Conservation): Splitting a directory's files into `kept` individual
    nodes plus a folded `SmallFiles` bucket preserves exact byte totals (`keptSum + foldedSum = totalSum`). -/
theorem fold_small_files_conserves_dir_bytes :
    ∀ (files : List Nat) (threshold : Nat),
      let kept := files.filter (fun sz => threshold ≤ sz)
      let folded := files.filter (fun sz => !(threshold ≤ sz))
      kept.sum + folded.sum = files.sum
  | [], _ => by simp
  | x :: xs, threshold => by
      have ih := fold_small_files_conserves_dir_bytes xs threshold
      by_cases h : threshold ≤ x
      · simp [h] at ih ⊢
        omega
      · simp [h] at ih ⊢
        omega

end InodeLensProofs.TreeAccounting
