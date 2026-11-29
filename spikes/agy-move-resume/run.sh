#!/usr/bin/env bash
# Spike agy-move-resume (ADR 0033 point 3): does an agy conversation, resumed by id with a
# new cwd after its folder moved, work against the new folder?
# Runs ONE real agy session on a tiny prompt (costs a little quota). Scratch dirs only.
# Usage: spikes/agy-move-resume/run.sh        Result: spikes/agy-move-resume/out/result.txt
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
acp="$here/../agy-headless/acp.py"
base=/tmp/agy-move-spike
rm -rf "$base" && mkdir -p "$base/before" "$base/after" "$here/out"
repo="$base/before/repo"
mkdir -p "$repo" && git -C "$repo" init -q && echo "MARKER-BEFORE-7731" > "$repo/marker.txt"

echo "== 1. new session in $repo"
ACP_CWD="$repo" PROMPT="Read the file marker.txt in the current directory with your tools and reply with its exact contents only." \
  python3 "$acp" move-1-new hello | tee "$here/out/1-new.txt"
sid=$(sed -n 's/^>> session //p' "$here/out/1-new.txt" | head -1)
[[ -n $sid ]] || { echo "no session id"; exit 1; }

echo "== 2. move the folder"
mv "$repo" "$base/after/repo"
repo="$base/after/repo"
echo "MOVED-AFTER-4412" > "$repo/moved.txt"

echo "== 3. resume $sid with cwd $repo (session/resume, as Dovetail does)"
ACP_CWD="$repo" RESUME_ID="$sid" RESUME_METHOD=session/resume \
  PROMPT="Run pwd with your terminal tool, then read moved.txt in the current directory. Reply with two lines: the pwd output, then the file's exact contents." \
  python3 "$acp" move-2-resume resume | tee "$here/out/2-resume.txt"

{
  echo "session: $sid"
  grep -q "$base/after/repo" "$here/out/2-resume.txt" && echo "PASS pwd is the new folder" || echo "FAIL pwd not the new folder"
  grep -q "MOVED-AFTER-4412" "$here/out/2-resume.txt" && echo "PASS read a file only in the new folder" || echo "FAIL could not read moved.txt"
  grep -q "$base/before" "$here/out/2-resume.txt" && echo "NOTE old path mentioned after resume" || true
} | tee "$here/out/result.txt"
