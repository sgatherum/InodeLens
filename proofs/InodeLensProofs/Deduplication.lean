/-!
# Formal Verification of Block Deduplication & Safe Duplicate Selection (`src/scanner.rs`, `src/dupes.rs`)

Models:
1. Physical inode `(dev, ino)` and APFS clone `(dev, clone_id)` block deduplication during scanning,
2. `DuplicateGroup::apply_strategy` keeper election, macOS creative-library bundle locking
   (`.photoslibrary`, `.fcpbundle`, `.logicx`, `.app`), and zero-gain APFS clone exclusion.

Proves:
- **Single-Attribution Block Theorem**: When `k + 1` hardlinks or APFS clones reference the same
  physical extent of size `blockBytes`, the scanner attributes **exactly `blockBytes`** total (never `(k + 1) * blockBytes`).
- **Zero Data-Loss Theorem**: For any non-empty duplicate group (`copies ≠ []`), `markGroupWithKeeper`
  guarantees at least one copy remains **unselected (`selected = false`)** — `InodeLens` can never
  select every copy of a file for removal.
- **Protected Library Preservation Theorem**: No copy with `lockedInLibrary = true` is ever selected.
- **Zero-Gain Clone Exclusion Theorem**: No copy sharing physical blocks (`sharesPhysicalBlocks = true`)
  is auto-selected for deletion.
-/

namespace InodeLensProofs.Deduplication

-- ============================================================================
-- Section 1: Scanner Hardlink & APFS Clone Single-Attribution Proofs
-- ============================================================================

/-- Scanner attribution for a sequence of `n` directory entries all referencing the same physical
    `(dev, ino)` or `(dev, clone_id)` extent of `blockBytes`. First sighting (`seen = false`) counts
    `blockBytes` and marks `seen = true`; every subsequent sighting counts `0`. -/
def scanSharedExtentBytes : Bool → Nat → Nat → Nat
  | _, 0, _ => 0
  | false, count + 1, blockBytes => blockBytes + scanSharedExtentBytes true count blockBytes
  | true, count + 1, blockBytes => 0 + scanSharedExtentBytes true count blockBytes

theorem scanSharedExtentBytes_already_seen (count blockBytes : Nat) :
    scanSharedExtentBytes true count blockBytes = 0 := by
  induction count with
  | zero => rfl
  | succ n ih => simp [scanSharedExtentBytes, ih]

/-- Theorem (No Hardlink/Clone Double-Counting): Any `k + 1` hardlinks or APFS clones sharing one
    physical extent of `blockBytes` contribute **exactly `blockBytes`** to the scanned tree. -/
theorem shared_extent_counted_exactly_once (extraLinks blockBytes : Nat) :
    scanSharedExtentBytes false (extraLinks + 1) blockBytes = blockBytes := by
  simp [scanSharedExtentBytes, scanSharedExtentBytes_already_seen]

-- ============================================================================
-- Section 2: Duplicate Finder Zero Data-Loss & Library-Lock Proofs
-- ============================================================================

structure CopyMeta where
  dev : Nat
  ino : Nat
  cloneId : Option Nat
  lockedInLibrary : Bool
  deriving DecidableEq, Repr

structure MarkedCopy where
  metaInfo : CopyMeta
  sharesPhysicalBlocks : Bool
  selected : Bool
  deriving DecidableEq, Repr

/-- Whether candidate `c` shares physical blocks (hardlink or APFS clone) with keeper `k`. -/
def sharesBlocks (c k : CopyMeta) : Bool :=
  (c.ino != 0 && c.dev == k.dev && c.ino == k.ino) ||
  match c.cloneId, k.cloneId with
  | some cid1, some cid2 => c.dev == k.dev && cid1 == cid2
  | _, _ => false

/-- Marks one copy at `curIdx` against elected `keeperIdx` and `keeperMeta?`. -/
def markOneCopy (keeperMeta? : Option CopyMeta) (keeperIdx curIdx : Nat) (c : CopyMeta) : MarkedCopy :=
  if curIdx == keeperIdx || c.lockedInLibrary then
    { metaInfo := c, sharesPhysicalBlocks := false, selected := false }
  else
    let shares := match keeperMeta? with
      | some k => sharesBlocks c k
      | none => false
    { metaInfo := c, sharesPhysicalBlocks := shares, selected := !shares }

/-- Structural recursive pass over all copies starting at index `curIdx`. -/
def markCopiesAux (keeperMeta? : Option CopyMeta) (keeperIdx curIdx : Nat) : List CopyMeta → List MarkedCopy
  | [] => []
  | c :: cs => markOneCopy keeperMeta? keeperIdx curIdx c :: markCopiesAux keeperMeta? keeperIdx (curIdx + 1) cs

/-- Mirrors `DuplicateGroup::apply_strategy` given a chosen `keeperIdx < copies.length`. -/
def markGroupWithKeeper (copies : List CopyMeta) (keeperIdx : Nat) : List MarkedCopy :=
  markCopiesAux copies[keeperIdx]? keeperIdx 0 copies

theorem markCopiesAux_length (k? : Option CopyMeta) (keeperIdx curIdx : Nat) (cs : List CopyMeta) :
    (markCopiesAux k? keeperIdx curIdx cs).length = cs.length := by
  induction cs generalizing curIdx with
  | nil => rfl
  | cons _ rest ih => simp [markCopiesAux, ih]

/-- Theorem: `markGroupWithKeeper` preserves the exact number of copies in the group. -/
theorem markGroup_length (copies : List CopyMeta) (keeperIdx : Nat) :
    (markGroupWithKeeper copies keeperIdx).length = copies.length :=
  markCopiesAux_length _ _ 0 copies

theorem keeper_exists_in_aux
    (k? : Option CopyMeta) (keeperIdx curIdx : Nat) (cs : List CopyMeta)
    (hlo : curIdx ≤ keeperIdx) (hhi : keeperIdx < curIdx + cs.length) :
    ∃ kept ∈ markCopiesAux k? keeperIdx curIdx cs, kept.selected = false := by
  induction cs generalizing curIdx with
  | nil => simp at hhi; omega
  | cons c rest ih =>
      simp [markCopiesAux]
      by_cases heq : curIdx = keeperIdx
      · left
        subst heq
        simp [markOneCopy]
      · right
        have hlo' : curIdx + 1 ≤ keeperIdx := by omega
        have hhi' : keeperIdx < (curIdx + 1) + rest.length := by
          simp at hhi
          omega
        exact ih (curIdx + 1) hlo' hhi'

/-- Theorem (Zero Data-Loss Guarantee): Whenever `keeperIdx < copies.length`, at least one copy
    is guaranteed to remain unselected (`selected = false`, never marked for deletion). -/
theorem keeper_never_selected
    (copies : List CopyMeta) (keeperIdx : Nat)
    (hlt : keeperIdx < copies.length) :
    ∃ kept ∈ markGroupWithKeeper copies keeperIdx, kept.selected = false :=
  keeper_exists_in_aux copies[keeperIdx]? keeperIdx 0 copies (Nat.zero_le _) (by omega)

/-- Corollary: Every non-empty duplicate group (`c0 :: rest`) retains at least one unselected copy. -/
theorem nonempty_group_always_keeps_copy
    (c0 : CopyMeta) (rest : List CopyMeta) :
    ∃ kept ∈ markGroupWithKeeper (c0 :: rest) 0, kept.selected = false :=
  keeper_never_selected (c0 :: rest) 0 (by simp)

theorem markOneCopy_locked_not_selected
    (k? : Option CopyMeta) (keeperIdx curIdx : Nat) (c : CopyMeta)
    (hlocked : c.lockedInLibrary = true) :
    (markOneCopy k? keeperIdx curIdx c).selected = false := by
  simp [markOneCopy, hlocked]

theorem aux_locked_never_selected
    (k? : Option CopyMeta) (keeperIdx curIdx : Nat) (cs : List CopyMeta) (mc : MarkedCopy)
    (hmem : mc ∈ markCopiesAux k? keeperIdx curIdx cs)
    (hlocked : mc.metaInfo.lockedInLibrary = true) :
    mc.selected = false := by
  induction cs generalizing curIdx with
  | nil => contradiction
  | cons c rest ih =>
      simp [markCopiesAux] at hmem
      rcases hmem with rfl | htail
      · have hc : c.lockedInLibrary = true := by
          unfold markOneCopy at hlocked
          split at hlocked <;> exact hlocked
        exact markOneCopy_locked_not_selected k? keeperIdx curIdx c hc
      · exact ih (curIdx + 1) htail

/-- Theorem (Creative Library Bundle Protection): No copy inside a protected macOS bundle
    (`lockedInLibrary = true`, e.g. `.photoslibrary`, `.fcpbundle`, `.logicx`, `.app`) is ever selected. -/
theorem locked_library_never_selected
    (copies : List CopyMeta) (keeperIdx : Nat) (mc : MarkedCopy)
    (hmem : mc ∈ markGroupWithKeeper copies keeperIdx)
    (hlocked : mc.metaInfo.lockedInLibrary = true) :
    mc.selected = false :=
  aux_locked_never_selected _ _ 0 copies mc hmem hlocked

theorem aux_shared_clone_never_selected
    (k? : Option CopyMeta) (keeperIdx curIdx : Nat) (cs : List CopyMeta) (mc : MarkedCopy)
    (hmem : mc ∈ markCopiesAux k? keeperIdx curIdx cs)
    (hshares : mc.sharesPhysicalBlocks = true) :
    mc.selected = false := by
  induction cs generalizing curIdx with
  | nil => contradiction
  | cons c rest ih =>
      simp [markCopiesAux] at hmem
      rcases hmem with rfl | htail
      · unfold markOneCopy at hshares ⊢
        split at hshares
        · contradiction
        · rename_i hcond
          simp [hcond]
          simp at hshares ⊢
          exact hshares
      · exact ih (curIdx + 1) htail

/-- Theorem (Zero-Gain Clone Protection): No copy flagged as sharing physical APFS clone or hardlink
    blocks (`sharesPhysicalBlocks = true`) is ever auto-selected for deletion. -/
theorem shared_clone_never_selected
    (copies : List CopyMeta) (keeperIdx : Nat) (mc : MarkedCopy)
    (hmem : mc ∈ markGroupWithKeeper copies keeperIdx)
    (hshares : mc.sharesPhysicalBlocks = true) :
    mc.selected = false :=
  aux_shared_clone_never_selected _ _ 0 copies mc hmem hshares

end InodeLensProofs.Deduplication
