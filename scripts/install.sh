#!/usr/bin/env bash
# Install (or upgrade) the stable Dovetail into ~/.local/bin: `dovetail` (the core, the TUI, and the
# hooks and MCP bridge every session runs), its short name `dvtl`, and the window, `dovetail-gui`,
# with an entry in the app menu on Linux.
#
# Both programs are built from this checkout and replaced together, because the window refuses a
# `dovetail` of another version. Without Node or the web engine only `dovetail` is installed.
#
#   scripts/install.sh            # check, build, then install
#   scripts/install.sh --check    # only check whether Dovetail is running (exit 1 if so)
#
# Refuses while anything runs an installed program: the app or the window, and the hooks and MCP
# bridges its sessions start, so replacing it under them is how upgrades break running work
# (plan R5). Quit Dovetail, run this, open it again; sessions resume.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

bin="$HOME/.local/bin"
target="$bin/dovetail"
window="$bin/dovetail-gui"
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

# 1. Any process running an installed program (app, window, `dovetail mcp`, `dovetail hook`). This
#    works from inside a Dovetail slice too, where the runtime-dir variables point at a dev directory.
find_processes() {
  local program real pid path
  for program in "$target" "$window"; do
    [[ -e "$program" ]] || continue
    real="$(real_path "$program")"
    while read -r pid path; do
      # On Linux a binary replaced while running shows as "<path> (deleted)".
      if [[ "$path" == "$real" || "$path" == "$real (deleted)" ]]; then
        running+=("$(basename "$program") pid $pid")
      fi
    done < <(executables)
  done
}

# 2. A listening app socket in the live runtime dir, as dovetail-platform's `dirs` resolves it: on
#    Linux XDG_RUNTIME_DIR, else the temp dir Rust's std::env::temp_dir() uses (TMPDIR, else /tmp);
#    on macOS `run/` in the state folder. Never DOVETAIL_RUNTIME_DIR: inside a slice that is the
#    dev build's directory.
if [[ "$(uname -s)" == Darwin ]]; then
  runtime="${XDG_STATE_HOME:-$HOME/.local/state}/dovetail/run"
else
  runtime="${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}/dovetail"
fi
find_sockets() {
  [[ -d "$runtime" ]] || return 0
  local have_list=0 listening="" sock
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
}

refuse_if_running() {
  running=()
  find_processes
  find_sockets
  if [[ ${#running[@]} -gt 0 ]]; then
    local list
    list="$(printf '%s, ' "${running[@]}")"
    echo "close Dovetail first: it is running (${list%, }). Nothing was replaced." >&2
    exit 1
  fi
}

refuse_if_running
if [[ $check_only -eq 1 ]]; then
  echo "Dovetail is not running"
  exit 0
fi

# What the window needs beyond Rust. The terminal app is worth having without it.
missing=""
if ! command -v node >/dev/null || ! command -v npm >/dev/null; then
  missing="Node.js 22 or newer with npm, which builds its page"
elif [[ "$(uname -s)" == Linux ]] && ! pkg-config --exists webkit2gtk-4.1 2>/dev/null; then
  missing="the web engine WebKitGTK 4.1 with its development files, and pkg-config (Arch: webkit2gtk-4.1; Debian and Ubuntu: libwebkit2gtk-4.1-dev)"
elif ! (cd crates/dovetail-gui/ui && npm ci --no-audit --no-fund && npm run build); then
  missing="its page, which npm could not build (see above)"
fi
if [[ -n "$missing" ]]; then
  echo "the window cannot be built: it needs $missing. Installing the terminal app alone."
fi

packages=(-p dovetail)
[[ -n "$missing" ]] || packages+=(-p dovetail-gui)
build="${CARGO_TARGET_DIR:-target}"
cargo build --release --locked --target-dir "$build" "${packages[@]}"

# The build took minutes: someone may have opened Dovetail since.
refuse_if_running
# Copied beside its place first, so that a full disk breaks nothing.
mkdir -p "$bin"
cp "$build/release/dovetail" "$target.new"
[[ -n "$missing" ]] || cp "$build/release/dovetail-gui" "$window.new"
mv -f "$target.new" "$target"
echo "installed $target"
if [[ -z "$missing" ]]; then
  mv -f "$window.new" "$window"
  echo "installed $window"
elif [[ -e "$window" ]]; then
  echo "note: the window from an earlier install may not match any more; it says so when it cannot start" >&2
fi

# The app menu. The file is named after the window's class: that is how a desktop finds its icon.
if [[ -z "$missing" && "$(uname -s)" == Linux ]]; then
  share="${XDG_DATA_HOME:-$HOME/.local/share}"
  mkdir -p "$share/applications" "$share/icons/hicolor/scalable/apps"
  cp crates/dovetail-gui/icons/icon.svg "$share/icons/hicolor/scalable/apps/dovetail-gui.svg"
  cat >"$share/applications/dovetail-gui.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Dovetail
Comment=Run many Claude Code agents on one project
Exec="$window"
Icon=dovetail-gui
Terminal=false
Categories=Development;
StartupWMClass=dovetail-gui
EOF
  echo "installed the app menu entry Dovetail"
elif [[ -z "$missing" ]]; then
  echo "start the window with \`dovetail-gui\` in a terminal"
fi

# `dvtl`, the short name (ADR 0030 §8): a relative symlink beside the binary, so upgrades that
# replace `dovetail` keep it pointing at the new build. A real file by that name is the user's.
short="$bin/dvtl"
if [[ -e "$short" && ! -L "$short" ]]; then
  echo "warning: $short exists and is not a symlink; left it alone (\`dovetail\` still works)" >&2
else
  ln -sfn dovetail "$short"
  echo "installed $short -> dovetail"
fi

case ":$PATH:" in
  *":$bin:"*) ;;
  *) echo "note: $bin is not on PATH; add it so \`dovetail\` runs the installed build" ;;
esac
