#!/usr/bin/env bash
# SCRATCH ONLY: touches no real Dovetail state, no real repo and no Claude account. It runs the
# ssgit try-out (crates/dovetail/tests/ssgit_sequence.rs): a temp $HOME with a fake
# ~/Documents/ssgit (outer repo, no commits) and ~/Documents/ssgit/projects/landing-page (with a
# slice worktree, registered at the symlink ~/Documents/ssgit-landing-page), a fake Claude home,
# and every DOVETAIL_* dir in the temp dir. The real `dovetail` binary runs the sequence in
# docs/self-hosting.md "Example: folding a project into its company folder": each step's dry run
# first (checked to change nothing), then the step itself; then the result is checked.
#
#   scripts/try-project-move.sh          # print each dry run, then pass or fail
#   scripts/try-project-move.sh --all    # also print what each real step printed
#
# Paths in the output read <scratch>/home/Documents/... where yours read ~/Documents/...
set -euo pipefail
cd "$(dirname "$0")/.."

out=$(mktemp)
trap 'rm -f "$out"' EXIT
status=0
cargo test -q -p dovetail --test ssgit_sequence -- --nocapture >"$out" 2>&1 || status=$?
if [[ ${1:-} == --all ]]; then
    cat "$out"
else
    # The dry runs, then the test's verdict (and a failure's message).
    sed -n '/^=== dry run:/,/^=== end/p' "$out"
    grep -E '^(test result|thread|failures)' -A20 "$out" | grep -v '^--- step' || true
fi
exit "$status"
