import InodeLensProofs

/-!
# Executable Lean 4 Differential Verification Oracle (`proofs/Oracle.lean`)

Reads batch TSV queries from `stdin`, evaluates the machine-checked Lean 4 specification
functions in `InodeLensProofs.{Safety, TreeAccounting, Deduplication, UnusedConsolidation}`,
and prints one deterministic answer line per query so `cargo test` (`tests/differential_lean_oracle.rs`)
can verify 1-for-1 behavioral equivalence between production Rust (`src/*.rs`) and Lean 4.

Supported query lines:
- `EVAL\t<home>\t<norm_path>` -> `SAFE` | `CAUTION` | `FORBIDDEN`
- `MOVE\t<home>\t<norm_src>\t<norm_dst>` -> `OK_SAFE` | `OK_CAUTION` | `ERR`
- `RELOC\t<srcUsed>\t<srcFree>\t<srcTot>\t<dstUsed>\t<dstFree>\t<dstTot>\t<moved>\t<sym:0|1>`
    -> `<srcUsed'>\t<srcFree'>\t<dstUsed'>\t<dstFree'>`
- `DUPE\t<keeperIdx>\t<dev,ino,cloneOr0,locked0or1;...>`
    -> `<sel0or1,shares0or1;...>`
- `AGE\t<bytes,ageDays;...>`
    -> `<u30>\t<d30_90>\t<d90_180>\t<d180_365>\t<o365>`
-/

open InodeLensProofs.Safety
open InodeLensProofs.TreeAccounting
open InodeLensProofs.Deduplication
open InodeLensProofs.UnusedConsolidation

def splitPathSegs (norm : String) : PathSegs :=
  (norm.splitOn "/").filter (fun s => !s.isEmpty)

def verdictStr : SafetyVerdict → String
  | .safe => "SAFE"
  | .caution => "CAUTION"
  | .forbidden => "FORBIDDEN"

def parseNat (s : String) : Nat :=
  s.trim.toNat?.getD 0

def handleQuery (line : String) : String :=
  let cols := line.trim.splitOn "\t"
  match cols with
  | ["EVAL", homeStr, pathStr] =>
      let pol := policyWithHome (splitPathSegs homeStr)
      verdictStr (evaluate pol (splitPathSegs pathStr))

  | ["MOVE", homeStr, srcStr, dstStr] =>
      let pol := policyWithHome (splitPathSegs homeStr)
      match validateMove pol (splitPathSegs srcStr) (splitPathSegs dstStr) with
      | none => "ERR"
      | some .safe => "OK_SAFE"
      | some .caution => "OK_CAUTION"
      | some .forbidden => "ERR"

  | ["RELOC", sU, sF, sT, dU, dF, dT, mv, sym] =>
      let st : DualVolumeState := {
        srcUsed := parseNat sU
        srcFree := parseNat sF
        srcTotal := parseNat sT
        dstUsed := parseNat dU
        dstFree := parseNat dF
        dstTotal := parseNat dT
      }
      let out := relocateAcrossVolumes st (parseNat mv) (sym.trim == "1")
      s!"{out.srcUsed}\t{out.srcFree}\t{out.dstUsed}\t{out.dstFree}"

  | ["DUPE", kStr, itemsStr] =>
      let keeperIdx := parseNat kStr
      let rawItems := (itemsStr.splitOn ";").filter (fun s => !s.isEmpty)
      let copies : List CopyMeta := rawItems.map fun item =>
        match item.splitOn "," with
        | [devS, inoS, cloneS, lockS] =>
            let cid := parseNat cloneS
            {
              dev := parseNat devS
              ino := parseNat inoS
              cloneId := if cid == 0 then none else some cid
              lockedInLibrary := lockS.trim == "1"
            }
        | _ => { dev := 0, ino := 0, cloneId := none, lockedInLibrary := false }
      let marked := markGroupWithKeeper copies keeperIdx
      let parts := marked.map fun m =>
        let sel := if m.selected then "1" else "0"
        let sh := if m.sharesPhysicalBlocks then "1" else "0"
        s!"{sel},{sh}"
      String.intercalate ";" parts

  | ["AGE", itemsStr] =>
      let rawItems := (itemsStr.splitOn ";").filter (fun s => !s.isEmpty)
      let pairs : List (Nat × Nat) := rawItems.map fun item =>
        match item.splitOn "," with
        | [bS, dS] => (parseNat bS, parseNat dS)
        | _ => (0, 0)
      let b := buildAgeBuckets pairs
      s!"{b.under30d}\t{b.d30to90}\t{b.d90to180}\t{b.d180to365}\t{b.over365d}"

  | _ => "UNKNOWN"

partial def processLines (stdin : IO.FS.Stream) (stdout : IO.FS.Stream) : IO Unit := do
  let line ← stdin.getLine
  if line.isEmpty then
    return ()
  if !line.trim.isEmpty then
    let ans := handleQuery line
    stdout.putStrLn ans
  processLines stdin stdout

def main : IO Unit := do
  let stdin ← IO.getStdin
  let stdout ← IO.getStdout
  processLines stdin stdout
  stdout.flush
