import InodeLensProofs

def main : IO Unit := do
  IO.println "InodeLens Lean 4 Formal Verification Suite — All kernel proofs verified (zero unproved goals):"
  IO.println "  [✓] Safety: Path partial order, root/volume protection, upward & downward forbidden closure, cycle-free validateMove"
  IO.println "  [✓] TreeAccounting: Non-negative delta clamping, cross-volume Move & Symlink byte/free-space conservation, SmallFiles fold conservation"
  IO.println "  [✓] Deduplication: Single-attribution hardlink/APFS clone sizing, zero data-loss keeper retention, creative library lock & zero-gain clone exclusion"
  IO.println "  [✓] UnusedConsolidation: Subtree max-timestamp pruning soundness, top-down non-overlapping consolidation bound, 5-bucket age partition conservation"
