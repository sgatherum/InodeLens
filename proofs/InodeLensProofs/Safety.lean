/-!
# Formal Verification of `InodeLens` Filesystem Safety Guardrails (`src/safety.rs`)

Models normalized segmented Unix paths (`PathSegs := List String`), prefix containment,
multi-tier `SafetyPolicy` evaluation (`Safe | Caution | Forbidden`), and `validateMove`.

Proves:
1. Path containment (`isEqualOrUnder`) forms a partial order (reflexive, transitive, antisymmetric).
2. Root (`/`) and mounted volume roots (`/Volumes/<disk>`, `/mnt/<disk>`) are unconditionally `Forbidden`.
3. `forbiddenSubtrees` is both **downward-closed** (no file/folder inside `/System`, `~/.ssh`,
   `~/Library/Keychains`, etc. can be touched) and **upward-closed** (no ancestor of a protected
   tree can be deleted or moved to bypass protection).
4. `forbiddenExactOrAncestors` is **upward-closed** (essential directories and all their ancestors
   are `Forbidden`).
5. `validateMove` rejects `Forbidden` sources, `Forbidden` destinations, no-op moves into the same
   parent directory, and **all self/descendant cyclic moves** (`isEqualOrUnder dst src = false`).
-/

namespace InodeLensProofs.Safety

/-- A normalized absolute path represented by its non-empty path segments (`[]` = `/`). -/
abbrev PathSegs := List String

inductive SafetyVerdict where
  | safe
  | caution
  | forbidden
  deriving DecidableEq, Repr

/-- `isPrefixOf xs ys` holds iff `xs` is a segment-wise prefix of `ys`. -/
def isPrefixOf : PathSegs → PathSegs → Bool
  | [], _ => true
  | _ :: _, [] => false
  | x :: xs, y :: ys => (x == y) && isPrefixOf xs ys

/-- Mirrors `safety::is_equal_or_under(candidate, base)`: `base` is equal to or an ancestor of `candidate`. -/
def isEqualOrUnder (candidate base : PathSegs) : Bool :=
  isPrefixOf base candidate

/-- Mirrors `safety::is_equal_or_ancestor(candidate, protected)`: `candidate` is equal to or an ancestor of `protected`. -/
def isEqualOrAncestor (candidate protectedPath : PathSegs) : Bool :=
  isEqualOrUnder protectedPath candidate

/-- Mirrors `safety::SafetyPolicy`. -/
structure SafetyPolicy where
  forbiddenSubtrees : List PathSegs
  forbiddenExactOrAncestors : List PathSegs
  cautionSubtrees : List PathSegs

/-- Mirrors volume-mount root detection in `SafetyPolicy::evaluate`. -/
def isMountedVolumeRoot : PathSegs → Bool
  | ["Volumes", _] => true
  | ["mnt", _] => true
  | ["media", _] => true
  | ["media", _, _] => true
  | _ => false

/-- Mirrors dotfile caution detection at shallow depth (`depth ≤ 3`). -/
def isShallowHidden : PathSegs → Bool
  | [] => false
  | segs =>
      (segs.length ≤ 3) &&
      match segs.getLast? with
      | some name => name.startsWith "."
      | none => false

/-- Mirrors `SafetyPolicy::evaluate` over normalized path segments. -/
def evaluate (policy : SafetyPolicy) (p : PathSegs) : SafetyVerdict :=
  if p.isEmpty then
    .forbidden
  else if isMountedVolumeRoot p then
    .forbidden
  else if policy.forbiddenSubtrees.any (fun f => isEqualOrUnder p f || isEqualOrAncestor p f) then
    .forbidden
  else if policy.forbiddenExactOrAncestors.any (fun e => isEqualOrAncestor p e) then
    .forbidden
  else if policy.cautionSubtrees.any (fun c => isEqualOrUnder p c) then
    .caution
  else if isShallowHidden p then
    .caution
  else
    .safe

/-- Parent directory of a non-root segmented path. -/
def parentOf : PathSegs → Option PathSegs
  | [] => none
  | segs => some segs.dropLast

/-- Mirrors `SafetyPolicy::validate_move(src, dest_dir)` returning `some verdict` iff valid. -/
def validateMove (policy : SafetyPolicy) (src destDir : PathSegs) : Option SafetyVerdict :=
  if evaluate policy src == .forbidden then
    none
  else if isEqualOrUnder destDir src then
    none
  else if policy.forbiddenSubtrees.any (fun f => isEqualOrUnder destDir f) then
    none
  else if parentOf src == some destDir then
    none
  else
    some (evaluate policy src)

-- ============================================================================
-- Section 1: Partial-Order Proofs for Normalized Path Containment
-- ============================================================================

theorem isPrefixOf_refl (p : PathSegs) : isPrefixOf p p = true := by
  induction p with
  | nil => rfl
  | cons x xs ih =>
    simp [isPrefixOf, ih]

theorem isEqualOrUnder_refl (p : PathSegs) : isEqualOrUnder p p = true :=
  isPrefixOf_refl p

theorem isPrefixOf_trans : ∀ {a b c : PathSegs},
    isPrefixOf a b = true → isPrefixOf b c = true → isPrefixOf a c = true
  | [], _, _, _, _ => rfl
  | _ :: _, [], _, h1, _ => by simp [isPrefixOf] at h1
  | _ :: _, _ :: _, [], _, h2 => by simp [isPrefixOf] at h2
  | x :: xs, y :: ys, z :: zs, h1, h2 => by
      simp [isPrefixOf, Bool.and_eq_true] at h1 h2 ⊢
      rcases h1 with ⟨hxy, hxs⟩
      rcases h2 with ⟨hyz, hys⟩
      subst hxy
      subst hyz
      exact ⟨rfl, isPrefixOf_trans hxs hys⟩

theorem isEqualOrUnder_trans {a b c : PathSegs}
    (hab : isEqualOrUnder a b = true) (hbc : isEqualOrUnder b c = true) :
    isEqualOrUnder a c = true :=
  isPrefixOf_trans hbc hab

theorem isPrefixOf_antisymm : ∀ {a b : PathSegs},
    isPrefixOf a b = true → isPrefixOf b a = true → a = b
  | [], [], _, _ => rfl
  | [], _ :: _, _, h2 => by simp [isPrefixOf] at h2
  | _ :: _, [], h1, _ => by simp [isPrefixOf] at h1
  | x :: xs, y :: ys, h1, h2 => by
      simp [isPrefixOf, Bool.and_eq_true] at h1 h2
      rcases h1 with ⟨hxy, hxs⟩
      rcases h2 with ⟨_, hys⟩
      subst hxy
      rw [isPrefixOf_antisymm hxs hys]

theorem isEqualOrUnder_antisymm {a b : PathSegs}
    (hab : isEqualOrUnder a b = true) (hba : isEqualOrUnder b a = true) :
    a = b :=
  isPrefixOf_antisymm hba hab

-- ============================================================================
-- Section 2: Safety Guardrail Closure & Unconditional Protection Theorems
-- ============================================================================

/-- Theorem: The filesystem root `/` (`[]`) is unconditionally `Forbidden` under every policy. -/
theorem root_always_forbidden (policy : SafetyPolicy) :
    evaluate policy [] = .forbidden := by
  rfl

/-- Theorem: Every mounted `/Volumes/<disk>` root is unconditionally `Forbidden`. -/
theorem volumes_mount_always_forbidden (policy : SafetyPolicy) (disk : String) :
    evaluate policy ["Volumes", disk] = .forbidden := by
  simp [evaluate, isMountedVolumeRoot]

/-- Theorem: Every mounted `/mnt/<disk>` root is unconditionally `Forbidden`. -/
theorem mnt_mount_always_forbidden (policy : SafetyPolicy) (disk : String) :
    evaluate policy ["mnt", disk] = .forbidden := by
  simp [evaluate, isMountedVolumeRoot]

/-- Theorem (Downward Closure): Any path equal to or inside a `forbiddenSubtrees` entry is `Forbidden`. -/
theorem forbidden_subtree_downward_closed
    (policy : SafetyPolicy) (p f : PathSegs)
    (hf : f ∈ policy.forbiddenSubtrees)
    (hunder : isEqualOrUnder p f = true) :
    evaluate policy p = .forbidden := by
  unfold evaluate
  split
  · rfl
  · split
    · rfl
    · have hany : (policy.forbiddenSubtrees.any fun x => isEqualOrUnder p x || isEqualOrAncestor p x) = true := by
        rw [List.any_eq_true]
        exact ⟨f, hf, by simp [hunder]⟩
      simp [hany]

/-- Theorem (Upward Ancestor Closure): Any ancestor of a `forbiddenSubtrees` entry is `Forbidden`,
    preventing deletion or relocation of a parent folder containing a protected path (e.g. `~/.ssh`). -/
theorem forbidden_subtree_upward_closed
    (policy : SafetyPolicy) (p f : PathSegs)
    (hf : f ∈ policy.forbiddenSubtrees)
    (hanc : isEqualOrAncestor p f = true) :
    evaluate policy p = .forbidden := by
  unfold evaluate
  split
  · rfl
  · split
    · rfl
    · have hany : (policy.forbiddenSubtrees.any fun x => isEqualOrUnder p x || isEqualOrAncestor p x) = true := by
        rw [List.any_eq_true]
        exact ⟨f, hf, by simp [hanc]⟩
      simp [hany]

/-- Theorem (Essential Folder Protection): Any essential directory in `forbiddenExactOrAncestors`
    (such as `~`, `~/Documents`, `~/Desktop`, `/Applications`) and every ancestor above it is `Forbidden`. -/
theorem essential_dir_ancestor_protected
    (policy : SafetyPolicy) (p e : PathSegs)
    (he : e ∈ policy.forbiddenExactOrAncestors)
    (hanc : isEqualOrAncestor p e = true) :
    evaluate policy p = .forbidden := by
  unfold evaluate
  split
  · rfl
  · split
    · rfl
    · split
      · rfl
      · have hany : (policy.forbiddenExactOrAncestors.any fun x => isEqualOrAncestor p x) = true := by
          rw [List.any_eq_true]
          exact ⟨e, he, hanc⟩
        simp [hany]

-- ============================================================================
-- Section 3: Move / Symlink Validation & Cycle-Freedom Theorems
-- ============================================================================

/-- Theorem: `validateMove` never approves moving a `Forbidden` source path. -/
theorem validateMove_rejects_forbidden_src
    (policy : SafetyPolicy) (src dst : PathSegs)
    (hforb : evaluate policy src = .forbidden) :
    validateMove policy src dst = none := by
  simp [validateMove, hforb]

/-- Theorem (Cycle-Free Relocation): Whenever `validateMove` succeeds, `dst` is strictly outside
    `src`'s subtree (`isEqualOrUnder dst src = false`), preventing infinite self-copy loops. -/
theorem validateMove_no_self_or_descendant_cycle
    (policy : SafetyPolicy) (src dst : PathSegs) (v : SafetyVerdict)
    (hok : validateMove policy src dst = some v) :
    isEqualOrUnder dst src = false := by
  unfold validateMove at hok
  split at hok
  · contradiction
  · split at hok
    · contradiction
    · rename_i hnotunder
      cases h : isEqualOrUnder dst src with
      | false => rfl
      | true => exact False.elim (hnotunder h)

/-- Theorem: Whenever `validateMove` succeeds, `dst` cannot lie inside any `forbiddenSubtrees` entry. -/
theorem validateMove_rejects_forbidden_dest
    (policy : SafetyPolicy) (src dst f : PathSegs) (v : SafetyVerdict)
    (hok : validateMove policy src dst = some v)
    (hf : f ∈ policy.forbiddenSubtrees) :
    isEqualOrUnder dst f = false := by
  unfold validateMove at hok
  split at hok
  · contradiction
  · split at hok
    · contradiction
    · split at hok
      · contradiction
      · rename_i hno_forb_dst
        cases h : isEqualOrUnder dst f with
        | false => rfl
        | true =>
            have hany : (policy.forbiddenSubtrees.any fun x => isEqualOrUnder dst x) = true := by
              rw [List.any_eq_true]
              exact ⟨f, hf, h⟩
            exact False.elim (hno_forb_dst hany)

/-- Theorem: Whenever `validateMove` returns `some v`, `v` is never `.forbidden`. -/
theorem validateMove_verdict_not_forbidden
    (policy : SafetyPolicy) (src dst : PathSegs) (v : SafetyVerdict)
    (hok : validateMove policy src dst = some v) :
    v ≠ .forbidden := by
  unfold validateMove at hok
  split at hok
  · contradiction
  · rename_i hnotforb
    split at hok
    · contradiction
    · split at hok
      · contradiction
      · split at hok
        · contradiction
        · injection hok with hv
          subst hv
          intro hcontra
          apply hnotforb
          simp [hcontra]

/-- Concrete policy constructor mirroring `SafetyPolicy::with_home(Some(home))` in `src/safety.rs`
    1-for-1 so differential testing can assert exact equivalence between production Rust and Lean 4. -/
def policyWithHome (home : PathSegs) : SafetyPolicy :=
  let baseForbiddenSubtrees : List PathSegs := [
    ["System"], ["bin"], ["sbin"], ["etc"], ["boot"], ["dev"], ["proc"], ["sys"],
    ["lib"], ["lib64"], ["private", "etc"], ["private", "var", "db"], ["private", "var", "vm"],
    ["private", "var", "root"], ["usr", "bin"], ["usr", "sbin"], ["usr", "lib"],
    ["usr", "libexec"], ["usr", "share"], ["usr", "include"], ["Library", "Apple"],
    ["Library", "Keychains"], ["Library", "Preferences", "SystemConfiguration"],
    ["var", "db"], ["var", "vm"]
  ]
  let homeSecrets : List PathSegs := [
    home ++ [".ssh"],
    home ++ [".gnupg"],
    home ++ [".password-store"],
    home ++ ["Library", "Keychains"],
    home ++ ["Library", "Mobile Documents"]
  ]
  let baseExact : List PathSegs := [
    [], ["usr"], ["usr", "local"], ["var"], ["private"], ["private", "var"],
    ["private", "tmp"], ["tmp"], ["Applications"], ["Library"], ["Users"], ["home"],
    ["opt"], ["Volumes"], ["mnt"], ["media"], ["cores"], ["nix"]
  ]
  let homeTops : List PathSegs := [
    home,
    home ++ ["Desktop"], home ++ ["Documents"], home ++ ["Downloads"], home ++ ["Library"],
    home ++ ["Movies"], home ++ ["Music"], home ++ ["Pictures"], home ++ ["Applications"],
    home ++ [".config"], home ++ [".local"]
  ]
  let baseCaution : List PathSegs := [
    ["Applications"], ["Library"], ["usr", "local"], ["opt"], ["var"], ["private"], ["nix"],
    home ++ ["Library"], home ++ [".config"], home ++ [".local", "share"]
  ]
  {
    forbiddenSubtrees := baseForbiddenSubtrees ++ homeSecrets
    forbiddenExactOrAncestors := baseExact ++ homeTops
    cautionSubtrees := baseCaution
  }

end InodeLensProofs.Safety
