#!/usr/bin/env bash
# Install (or upgrade) the stable Dovetail into ~/.local/bin: `dovetail` (the core, the TUI, and the
# hooks and MCP bridge every session runs) and its short name `dvtl`.
#
#   scripts/install.sh            # check, then install
#   scripts/install.sh --check    # only check whether Dovetail is running (exit 1 if so)
#
# Refuses while anything runs the installed binary: the app itself, and the hooks and MCP
# bridges its sessions start, so replacing it under them is how upgrades break running work
# (plan R5). Quit Dovetail, run this, open it again; sessions resume.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

target="$HOME/.local/bin/dovetail"
check_only=0
for arg in "$@"; do
  case "$arg" in
    --check) check_only=1 ;;
    *) echo "install: unknown option $arg" >&2; exit 2 ;;
  esac
done

# `readlink -f` for macOS versions that lack it: resolves the folder and any chain of symlinks.
real_path() {
  local path="$1" dir link
  while [[ -L "$path" ]]; do
    dir="$(cd -P "$(dirname "$path")" && pwd)"
    link="$(readlink "$path")"
    case "$link" in
      /*) path="$link" ;;
      *) path="$dir/$link" ;;
    esac
  done
  printf '%s/%s\n' "$(cd -P "$(dirname "$path")" && pwd)" "$(basename "$path")"
}

# The executables in use, as "<pid> <path>" lines.
if [[ "$(uname -s)" == Darwin ]]; then
  # lsof prints "p<pid>" and then "n<path>" for each program text (libraries included) of this
  # user's processes. It exits 1 when any process could not be read.
  executables() {
    lsof -a -u "$(id -u)" -d txt -Fpn 2>/dev/null \
      | awk '/^p/ { pid = substr($0, 2) } /^n/ { print pid " " substr($0, 2) }' || true
  }
else
  executables() {
    local exe link pid
    for exe in /proc/[0-9]*/exe; do
      link="$(readlink "$exe" 2>/dev/null)" || continue
      pid="${exe#/proc/}"
      printf '%s %s\n' "${pid%/exe}" "$link"
    done
  }
fi

# 1. Any process running the installed binary (app, `dovetail mcp`, `dovetail hook`). This works
#    from inside a Dovetail slice too, where the runtime-dir variables point at a dev directory.
running=()
if [[ -e "$target" ]]; then
  real="$(real_path "$target")"
  while read -r pid path; do
    # On Linux a binary replaced while running shows as "<path> (deleted)".
    if [[ "$path" == "$real" || "$path" == "$real (deleted)" ]]; then
      running+=("pid $pid")
    fi
  done < <(executables)
fi

# 2. A listening app socket in the live runtime dir, as dovetail-platform's `dirs` resolves it: on
#    Linux XDG_RUNTIME_DIR, else the temp dir Rust's std::env::temp_dir() uses (TMPDIR, else /tmp);
#    on macOS `run/` in the state folder. Never DOVETAIL_RUNTIME_DIR: inside a slice that is the
#    dev build's directory.
if [[ "$(uname -s)" == Darwin ]]; then
  runtime="${XDG_STATE_HOME:-$HOME/.local/state}/dovetail/run"
else
  runtime="${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}/dovetail"
fi
if [[ -d "$runtime" ]]; then
  have_list=0
  listening=""
  # Captured first: `ss | grep -q` under pipefail can fail with SIGPIPE when grep exits early.
  if command -v ss >/dev/null; then
    have_list=1
    listening="$(ss -xlH 2>/dev/null || true)"
  elif [[ "$(uname -s)" == Darwin ]] && command -v lsof >/dev/null; then
    # The path shows only on the side that bound the socket, and only while it is open.
    have_list=1
    listening="$(lsof -a -u "$(id -u)" -U -Fn 2>/dev/null || true)"
  fi
  for sock in "$runtime"/*.sock; do
    [[ -S "$sock" ]] || continue
    # Without a list every socket file counts; with one, only a socket something holds open (a
    # crash can leave a stale file behind).
    if [[ $have_list -eq 0 || "$listening" == *"$sock"* ]]; then
      running+=("$sock")
    fi
  done
fi

if [[ ${#running[@]} -gt 0 ]]; then
  echo "close Dovetail first: it is running (${running[*]})" >&2
  exit 1
fi
if [[ $check_only -eq 1 ]]; then
  echo "Dovetail is not running"
  exit 0
fi

cargo install --locked --path crates/dovetail --root "$HOME/.local"
echo "installed $target"

# `dvtl`, the short name (ADR 0030 §8): a relative symlink beside the binary, so upgrades that
# replace `dovetail` keep it pointing at the new build. A real file by that name is the user's.
short="$(dirname "$target")/dvtl"
if [[ -e "$short" && ! -L "$short" ]]; then
  echo "warning: $short exists and is not a symlink; left it alone (\`dovetail\` still works)" >&2
else
  ln -sfn dovetail "$short"
  echo "installed $short -> dovetail"
fi

case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) echo "note: $HOME/.local/bin is not on PATH; add it so \`dovetail\` runs the installed build" ;;
esac
