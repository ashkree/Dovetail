#!/usr/bin/env bash
# Prepare this machine for running Dovetail, including on Dovetail's own repo.
# Safe to re-run: it updates installed files nobody edited and keeps the ones you did.
#
#   scripts/bootstrap.sh            # set up dirs, install role prompts, skills and recipe, check tools
#   scripts/bootstrap.sh --force    # also overwrite the installed files you edited
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
force=0
[[ "${1:-}" == "--force" ]] && force=1

data="${XDG_DATA_HOME:-$HOME/.local/share}/dovetail"
config="${XDG_CONFIG_HOME:-$HOME/.config}/dovetail"
state="${XDG_STATE_HOME:-$HOME/.local/state}/dovetail"

ok()   { printf '  \033[32m✓\033[0m %s\n' "$*"; }
warn() { printf '  \033[33m!\033[0m %s\n' "$*"; }
fail() { printf '  \033[31m✗\033[0m %s\n' "$*"; }

# Whether the installed file $2 is some version of the repo's file $1 (a path in the repo) from its
# git history, so nobody edited it. Without that history the answer is no.
is_old_copy() {
  local id versions
  id="$(git -C "$repo_root" hash-object --stdin <"$2" 2>/dev/null)" || return 1
  # The blob ids before and after every change to the file.
  versions="$(git -C "$repo_root" log -m --full-history --no-renames --no-abbrev --raw --format= -- "$1" 2>/dev/null)" || return 1
  [[ -n "$id" && "$versions" == *"$id"* ]]
}

# Installs the repo's file $1 (a path in the repo) as $2, called $3 in the output. An edited file is
# kept unless --force.
install_file() {
  local src="$repo_root/$1" dest="$2" label="$3"
  if [[ ! -e "$dest" ]]; then cp "$src" "$dest"; ok "$label installed"
  elif cmp -s "$src" "$dest"; then ok "$label (up to date)"
  elif [[ $force -eq 1 ]]; then cp "$src" "$dest"; ok "$label replaced (--force)"
  elif is_old_copy "$1" "$dest"; then cp "$src" "$dest"; ok "$label updated (yours was an older copy, not edited)"
  else warn "$label differs from the repo's copy; kept yours (--force to replace)"; fi
}

echo "Directories"
mkdir -p "$data/projects" "$config/roles" "$config/stages" "$config/projects" "$config/skills" "$state"
ok "$data"
ok "$config"
ok "$state"

echo "Role prompts"
for f in "$repo_root"/config/roles/*.md; do
  dest="$config/roles/$(basename "$f")"
  install_file "config/roles/$(basename "$f")" "$dest" "$(basename "$f")"
  # ADR 0016 renamed the tools (`ask_user` is `core_ask_user`, ...). The old names still answer
  # for one release, with a deprecation note; a prompt that still uses them needs --force.
  if grep -qE '`(ask_user|report_status|log_decision|create_task|start_slice|add_project)`' "$dest"; then
    warn "$(basename "$f") still names the old tools (ADR 0016); run scripts/bootstrap.sh --force to install the renamed ones"
  fi
done

echo "Stage prompts"
for f in "$repo_root"/config/stages/*.md; do
  install_file "config/stages/$(basename "$f")" "$config/stages/$(basename "$f")" "$(basename "$f")"
done

echo "Sizes and stages of work"
install_file config/pipeline.toml "$config/pipeline.toml" "pipeline.toml"

echo "Built-in skills"
if [[ -d "$repo_root/config/skills" ]]; then
  for skill_dir in "$repo_root"/config/skills/*/; do
    [[ -d "$skill_dir" ]] || continue
    skill_name="$(basename "$skill_dir")"
    dest_dir="$config/skills/$skill_name"
    mkdir -p "$dest_dir"
    while IFS= read -r -d '' src; do
      rel="${src#"$skill_dir"}"
      dest="$dest_dir/$rel"
      mkdir -p "$(dirname "$dest")"
      install_file "config/skills/$skill_name/$rel" "$dest" "$skill_name/$rel"
    done < <(find "$skill_dir" -type f -print0 | sort -z)
  done
fi

echo "Project recipe for Dovetail itself"
# The project id is the slug of the repo folder's name (lower-case, runs of other characters become
# one '-'), as dovetail_core::projects::slug does. If another repo already took the id, Dovetail
# numbers this one (e.g. dovetail-2); rename the installed file to match then.
project_id="$(basename "$repo_root" | tr '[:upper:]' '[:lower:]' | sed -E 's/[^a-z0-9]+/-/g; s/^-+//; s/-+$//')"
[[ -n "$project_id" ]] || project_id="project"
recipe="$config/projects/$project_id.toml"
install_file config/projects/dovetail.toml "$recipe" "$recipe (project id: $project_id)"
# R1 (ADR 0015): Dovetail's research goes to docs/research/ only when the installed recipe says so.
if grep -qE '^[[:space:]]*research_dir[[:space:]]*=' "$recipe" 2>/dev/null; then
  ok "research_dir set: $(grep -E '^[[:space:]]*research_dir[[:space:]]*=' "$recipe" | head -1 | sed -E 's/^[^=]*=[[:space:]]*//')"
else
  warn "no research_dir in $recipe: research goes to $data/projects/$project_id/research/ (--force installs the repo's: docs/research)"
fi

echo "Claude profiles"
# A profile is a Claude account per project (ADR 0009). Bootstrap never creates one: that needs a
# login, which `dovetail login <name>` runs.
if grep -qE '^[[:space:]]*\[profiles\]' "$config/config.toml" 2>/dev/null; then
  ok "profiles listed in $config/config.toml (dovetail login --list shows them)"
else
  ok "none: every project uses ~/.claude. For another account: dovetail login <name>, then profile = \"<name>\" in the project's recipe"
fi

echo "Tools"
need_version="2.1.224"
if command -v claude >/dev/null; then
  have="$(claude --version 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -1 || true)"
  if [[ -n "$have" && "$(printf '%s\n%s\n' "$need_version" "$have" | sort -V | head -1)" == "$need_version" ]]; then
    ok "claude $have (≥ $need_version for cross-session messaging)"
  else
    fail "claude ${have:-unknown}: need ≥ $need_version"
  fi
else
  fail "claude not found on PATH"
fi
command -v cargo >/dev/null && ok "$(cargo --version)" || fail "cargo not found (install rustup)"
command -v git   >/dev/null && ok "$(git --version)"   || fail "git not found"
# `dvtl` is the short name for `dovetail` (ADR 0030 §8); scripts/install.sh makes the symlink.
command -v dvtl  >/dev/null && ok "dvtl (short name for dovetail)" || warn "dvtl not found on PATH (scripts/install.sh installs it next to dovetail)"
command -v nvim  >/dev/null && ok "nvim (notes and worktree hand-off)" || warn "nvim not found (needed later for notes hand-off)"
if [[ "${TERM:-}" == *kitty* || -n "${KITTY_WINDOW_ID:-}" ]]; then
  ok "kitty detected (reading-mode figure graphics available)"
else
  warn "not running in kitty: reading-mode figures fall back to text"
fi

if [[ "$(uname -s)" == Darwin ]]; then
  echo "Memory caps"
  ok "macOS has no cgroup caps: nothing to set up here"
else
  echo "Memory caps (systemd-run --user)"
  if command -v systemd-run >/dev/null; then
    # The same properties a session gets (dovetail-core `memory`); Dovetail probes again at start.
    if systemd-run --user --scope --quiet --collect -p MemoryMax=64M -p MemorySwapMax=0 \
        -p OOMPolicy=continue true 2>/dev/null; then
      ok "per-session cgroup caps work without root"
    else
      warn "systemd-run --user --scope -p MemoryMax=… failed: sessions will run without memory caps"
    fi
  else
    fail "systemd-run not found: caps will be unavailable"
  fi
fi

echo "Messaging blockers"
blocked=0
for v in CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC DISABLE_TELEMETRY DO_NOT_TRACK DISABLE_GROWTHBOOK; do
  if [[ -n "${!v:-}" ]]; then warn "$v is set: it can silently disable cross-session messaging"; blocked=1; fi
done
[[ $blocked -eq 0 ]] && ok "none set"

echo
echo "Done. Nothing was written into any repository."
