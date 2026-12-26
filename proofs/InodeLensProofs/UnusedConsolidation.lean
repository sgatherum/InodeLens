/-!
# Formal Verification of Subtree Activity Propagation & Unused Consolidation (`src/unused.rs`)

Models:
1. Upward `max` timestamp propagation (`FileTree::record_activity`),
2. Top-down dormant subtree consolidation (`unused::collect_unused_top_down`),
3. The 5-bucket `AgeDistribution` partition (`< 30d`, `30–90d`, `90–180d`, `180–365d`, `365d+`).

Proves:
- **Dormant Pruning Soundness**: Because a directory's `last_activity` is at least the maximum timestamp
  across all children (including folded `SmallFiles`), `dir.last_activity ≤ cutoff` implies **every**
  descendant has `activity ≤ cutoff`.
- **No Double-Counting in Consolidated Unused Reports**: Top-down consolidation either emits a dormant
  directory once (and stops descending) or descends into its children; therefore the sum of reported
  unused bytes never exceeds the total physical bytes of the scanned tree.
- **Age Histogram Exhaustiveness & Conservation**: Partitioning files across the 5 age buckets strictly
  conserves total storage bytes (`b0 + b1 + b2 + b3 + b4 = totalBytes`).
-/

namespace InodeLensProofs.UnusedConsolidation

-- ============================================================================
-- Section 1: Subtree Activity Monotonicity & Dormant Pruning Soundness
-- ============================================================================

/-- Maximum activity timestamp across a list of child timestamps. -/
def maxTimestamp : List Nat → Nat
  | [] => 0
  | t :: ts => max t (maxTimestamp ts)

theorem child_le_maxTimestamp {t : Nat} {ts : List Nat} (hmem : t ∈ ts) :
    t ≤ maxTimestamp ts := by
  induction ts with
  | nil => contradiction
  | cons x xs ih =>
      simp [List.mem_cons] at hmem
      unfold maxTimestamp
      rcases hmem with rfl | hrest
      · omega
      · have hle := ih hrest
        omega

/-- Theorem (Dormant Subtree Soundness): If a directory's propagated `lastActivity` (`≥ maxTimestamp childTimes`)
    is at or before `cutoff`, then **every** child (and folded `SmallFiles` bucket) inside it is also `≤ cutoff`. -/
theorem dormant_dir_implies_all_children_dormant
    (dirActivity cutoff : Nat) (childTimes : List Nat)
    (hprop : maxTimestamp childTimes ≤ dirActivity)
    (hdormant : dirActivity ≤ cutoff) :
    ∀ t ∈ childTimes, t ≤ cutoff := by
  intro t ht
  have h1 := child_le_maxTimestamp ht
  omega

-- ============================================================================
-- Section 2: Top-Down Consolidation Byte Bound (Zero Double-Counting)
-- ============================================================================

/-- Abstract storage tree where a directory's size equals its own metadata bytes plus its children's sizes. -/
inductive StorageNode where
  | file (bytes : Nat) (lastUsed : Nat)
  | dir (umbrella : Bool) (ownBytes : Nat) (lastUsed : Nat) (children : List StorageNode)
  deriving Repr

mutual
  def totalTreeBytes : StorageNode → Nat
    | .file bytes _ => bytes
    | .dir _ own _ kids => own + totalListBytes kids

  def totalListBytes : List StorageNode → Nat
    | [] => 0
    | n :: ns => totalTreeBytes n + totalListBytes ns
end

mutual
  /-- Mirrors `unused::collect_unused_top_down`:
      - If a non-umbrella directory is dormant (`lastUsed ≤ cutoff`) and meets `minBytes`, emit the
        consolidated directory (`totalTreeBytes node`) and DO NOT descend into its children.
      - Otherwise descend into its children. -/
  def consolidatedUnusedBytes (cutoff minBytes : Nat) : StorageNode → Nat
    | .file bytes ts =>
        if bytes ≥ minBytes && ts ≤ cutoff then bytes else 0
    | .dir umbrella own ts kids =>
        if own + totalListBytes kids < minBytes then
          0
        else if !umbrella && ts ≤ cutoff then
          own + totalListBytes kids
        else
          consolidatedListBytes cutoff minBytes kids

  def consolidatedListBytes (cutoff minBytes : Nat) : List StorageNode → Nat
    | [] => 0
    | n :: ns => consolidatedUnusedBytes cutoff minBytes n + consolidatedListBytes cutoff minBytes ns
end

mutual
  /-- Theorem (Zero Double-Counting in Unused Discovery):
      Top-down subtree consolidation never reports more unused bytes than physically exist in the tree. -/
  theorem consolidatedUnused_le_total (cutoff minBytes : Nat) :
      ∀ (node : StorageNode), consolidatedUnusedBytes cutoff minBytes node ≤ totalTreeBytes node
    | .file bytes ts => by
        unfold consolidatedUnusedBytes totalTreeBytes
        split <;> omega
    | .dir umbrella own ts kids => by
        unfold consolidatedUnusedBytes totalTreeBytes
        have hkids := consolidatedList_le_total cutoff minBytes kids
        split
        · omega
        · split
          · omega
          · omega

  theorem consolidatedList_le_total (cutoff minBytes : Nat) :
      ∀ (nodes : List StorageNode), consolidatedListBytes cutoff minBytes nodes ≤ totalListBytes nodes
    | [] => by simp [consolidatedListBytes, totalListBytes]
    | n :: ns => by
        unfold consolidatedListBytes totalListBytes
        have hn := consolidatedUnused_le_total cutoff minBytes n
        have hns := consolidatedList_le_total cutoff minBytes ns
        omega
end

-- ============================================================================
-- Section 3: 5-Bucket Storage Age Distribution Conservation
-- ============================================================================

structure AgeBuckets where
  under30d : Nat
  d30to90 : Nat
  d90to180 : Nat
  d180to365 : Nat
  over365d : Nat
  deriving DecidableEq, Repr

def AgeBuckets.total (b : AgeBuckets) : Nat :=
  b.under30d + b.d30to90 + b.d90to180 + b.d180to365 + b.over365d

/-- Mirrors `unused::accumulate_age_distribution` for one file of `(bytes, ageDays)`. -/
def addFileToBuckets (b : AgeBuckets) (bytes ageDays : Nat) : AgeBuckets :=
  if ageDays < 30 then
    { b with under30d := b.under30d + bytes }
  else if ageDays < 90 then
    { b with d30to90 := b.d30to90 + bytes }
  else if ageDays < 180 then
    { b with d90to180 := b.d90to180 + bytes }
  else if ageDays < 365 then
    { b with d180to365 := b.d180to365 + bytes }
  else
    { b with over365d := b.over365d + bytes }

def buildAgeBuckets : List (Nat × Nat) → AgeBuckets
  | [] => { under30d := 0, d30to90 := 0, d90to180 := 0, d180to365 := 0, over365d := 0 }
  | (bytes, ageDays) :: rest => addFileToBuckets (buildAgeBuckets rest) bytes ageDays

def sumFileBytes : List (Nat × Nat) → Nat
  | [] => 0
  | (bytes, _) :: rest => bytes + sumFileBytes rest

theorem addFileToBuckets_total (b : AgeBuckets) (bytes ageDays : Nat) :
    (addFileToBuckets b bytes ageDays).total = b.total + bytes := by
  unfold addFileToBuckets
  by_cases h1 : ageDays < 30
  · simp [h1, AgeBuckets.total]; omega
  · by_cases h2 : ageDays < 90
    · simp [h1, h2, AgeBuckets.total]; omega
    · by_cases h3 : ageDays < 180
      · simp [h1, h2, h3, AgeBuckets.total]; omega
      · by_cases h4 : ageDays < 365
        · simp [h1, h2, h3, h4, AgeBuckets.total]; omega
        · simp [h1, h2, h3, h4, AgeBuckets.total]; omega

/-- Theorem (5-Bucket Age Bar Exact Partition):
    The 5 storage-age buckets (`< 30d`, `30–90d`, `90–180d`, `180–365d`, `365d+`) form a mutually
    exclusive and exhaustive partition whose sum equals 100% of the scanned files' bytes. -/
theorem buildAgeBuckets_conserves_all_bytes (files : List (Nat × Nat)) :
    (buildAgeBuckets files).total = sumFileBytes files := by
  induction files with
  | nil => rfl
  | cons head rest ih =>
      rcases head with ⟨bytes, ageDays⟩
      simp [buildAgeBuckets, sumFileBytes, addFileToBuckets_total, ih]
      omega

end InodeLensProofs.UnusedConsolidation
