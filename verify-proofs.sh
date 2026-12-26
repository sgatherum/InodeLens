#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
export PATH="$HOME/.elan/bin:$PATH"

if ! command -v lake >/dev/null 2>&1; then
    echo "Error: Lean 4 'lake' not found. Install via elan: https://lean-lang.org/lean4/doc/setup.html" >&2
    exit 1
fi

STAGE_DIR="/tmp/InodeLens-proofs-verify"
rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR"
cp -R "$SCRIPT_DIR/proofs/." "$STAGE_DIR/"
rm -rf "$STAGE_DIR/.lake"

echo "Checking for forbidden 'sorry' or custom 'axiom' declarations..."
if grep -rn '\bsorry\b' "$STAGE_DIR/InodeLensProofs" "$STAGE_DIR/Main.lean" "$STAGE_DIR/Oracle.lean"; then
    echo "Error: 'sorry' placeholder found in Lean proofs!" >&2
    exit 1
fi
if grep -rn '^\s*axiom\b' "$STAGE_DIR/InodeLensProofs" "$STAGE_DIR/Main.lean" "$STAGE_DIR/Oracle.lean"; then
    echo "Error: custom 'axiom' declaration found in Lean proofs!" >&2
    exit 1
fi

echo "Running Lean 4 kernel verification (lake build)..."
(cd "$STAGE_DIR" && lake build && lake env lean --run Main.lean && printf "EVAL\t/Users/alex\t/Users/alex/.ssh/id_ed25519\n" | lake env lean --run Oracle.lean)
rm -rf "$STAGE_DIR"
echo "All Lean 4 proofs verified cleanly."
