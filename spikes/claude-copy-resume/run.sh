#!/usr/bin/env bash
# Spike (ADR 0040, milestone 3): does a Claude Code chat resume in another worktree of the same
# repo, again and again, once its transcript is moved to that folder's project folder?
# Real sessions, on a scratch repo only. HOPS turns with the smallest model, each capped.
#   run.sh --check   prepares and cleans up everything, starts no session
set -euo pipefail

hops=${HOPS:-6}
word="walnut-$RANDOM"
home=${CLAUDE_CONFIG_DIR:-$HOME/.claude}
dir=$(realpath "$(mktemp -d "${TMPDIR:-/tmp}/copy-resume-XXXXXX")")
session=$(cat /proc/sys/kernel/random/uuid)
encoded() { sed 's/[^A-Za-z0-9]/-/g' <<<"$1"; }
filed() { echo "$home/projects/$(encoded "$dir/copy-$1")"; }
clean() { rm -rf -- "$dir" "$(filed 1)" "$(filed 2)"; }
trap clean EXIT

git init -q -b main "$dir/repo"
git -C "$dir/repo" -c user.name=spike -c user.email=spike@localhost commit -q --allow-empty -m one
for n in 1 2; do git -C "$dir/repo" worktree add -q --detach "$dir/copy-$n"; done

turn() { # copy, flags..., prompt
    local copy=$1; shift
    (cd "$dir/copy-$copy" && claude -p --model haiku --max-budget-usd 0.10 --output-format json \
        --strict-mcp-config --allowedTools "Bash(pwd)" "$@" </dev/null)
}

if [[ ${1:-} == --check ]]; then
    echo "ready: $(git -C "$dir/repo" worktree list | wc -l) worktrees, chats would be in $(filed 1)"
    exit 0
fi

ask='Run pwd. Then answer with one line: the word I gave you, a space, and what pwd printed.'
turn 1 --session-id "$session" "The word is $word. Answer: ok" | jq -c '{result, cost: .total_cost_usd}'
at=1; failed=0
for ((i = 1; i <= hops; i++)); do
    to=$((3 - at))
    mkdir -p "$(filed $to)"
    mv -- "$(filed $at)/$session.jsonl" "$(filed $to)/"
    [[ ! -d $(filed $at)/$session ]] || mv -- "$(filed $at)/$session" "$(filed $to)/"
    at=$to
    out=$(turn $at --resume "$session" "$ask" || true)
    said=$(jq -r '.result // "no result"' <<<"$out")
    same=$(jq -r --arg s "$session" '.session_id == $s' <<<"$out")
    ok=no; [[ $said == *"$word"* && $said == *"copy-$at"* && $same == true ]] && ok=yes || failed=1
    jq -c --arg hop "$i to copy-$at" --arg ok "$ok" --arg same "$same" \
        '{hop: $hop, ok: $ok, same_session: $same, result, cost: .total_cost_usd}' <<<"$out"
done
exit $failed
