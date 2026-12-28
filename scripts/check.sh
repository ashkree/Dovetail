#!/usr/bin/env bash
# The wave gate (AGENTS.md "How to work" 3), plus mechanical checks for rules agents keep missing.
# Run before reporting a wave or a fix done. Exits non-zero on the first failure.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

# The window's page: its types, and that it builds.
if command -v npm >/dev/null; then
    (cd crates/dovetail-gui/ui && { [[ -d node_modules ]] || npm ci --no-audit --no-fund; } && npm run --silent build)
else
    echo "check.sh: no npm, so the window's page was not checked" >&2
fi

# Also enforced by `cargo test` (CODING_STANDARDS.md "Architecture", schema changes go through
# migrations): migrations are contiguous and listed in order
# (dovetail-core `storage::tests::migrations_are_contiguous_and_listed_in_order`).

# Parallel branches each take "the next" migration number; the second to merge clashes. A migration
# this branch adds must not reuse a number main already has under another name. Offline, the last
# fetched origin/main is used.
git fetch -q origin main 2>/dev/null || true
if git rev-parse -q --verify origin/main >/dev/null; then
    mig=crates/dovetail-core/src/storage/migrations
    clashes=""
    for db in state registry usage; do
        main_files=$(git ls-tree --name-only origin/main -- "$mig/$db/" "crates/dovetail-core/src/db/migrations/$db/" | xargs -rn1 basename | sort -u)
        for f in "$mig/$db"/*.sql; do
            name=$(basename "$f")
            grep -qxF "$name" <<<"$main_files" && continue
            num=${name%%_*}
            if taken=$(grep -E "^${num}_" <<<"$main_files"); then
                clashes+="$db/$name: main already has $db/$taken"$'\n'
            fi
        done
    done
    if [[ -n $clashes ]]; then
        echo "check.sh: migration numbers clash with origin/main; renumber yours after main's last:" >&2
        printf '%s' "$clashes" >&2
        exit 1
    fi
fi

# CODING_STANDARDS.md "Code": typed (thiserror) errors in libraries; String errors only in the binary.
libs=(crates/dovetail-api crates/dovetail-core crates/dovetail-driver crates/dovetail-gui crates/dovetail-mock crates/dovetail-platform crates/dovetail-tools crates/dovetail-tui)
if hits=$(grep -rnE 'Result<[^;{]*,[[:space:]]*String>' "${libs[@]/%//src}"); then
    echo "check.sh: library code returns String errors; use a thiserror type:" >&2
    echo "$hits" >&2
    exit 1
fi

# CODING_STANDARDS.md "Architecture": the core / UI boundary is message-passing (decision 15). The TUI
# sends Commands; it never spawns processes or writes files itself. Nor does the window, but for the
# files that start it, find `dovetail` and write its log. Test modules are skipped: by
# convention each file's `#[cfg(test)]` module comes last, so everything after it is ignored.
tui_banned='std::process|Command::new|fs::write|File::create|create_dir|remove_file|OpenOptions'
hits=$(find crates/dovetail-tui/src crates/dovetail-gui/src -name '*.rs' \
        ! -path '*-gui/src/launch.rs' ! -path '*-gui/src/connect.rs' ! -path '*-gui/src/logging.rs' -exec awk -v pat="$tui_banned" '
        FNR == 1 { in_test = 0 }
        /^#\[cfg\(test\)\]/ { in_test = 1 }
        !in_test && $0 ~ pat { print FILENAME ":" FNR ": " $0 }
    ' {} +)
if [[ -n $hits ]]; then
    echo "check.sh: a screen spawns processes or writes files; send a Command to the core instead:" >&2
    echo "$hits" >&2
    exit 1
fi

# AGENTS.md "Architecture rules": dovetail-tui, dovetail-gui and dovetail-mock must not depend on dovetail-tools.
for manifest in crates/dovetail-tui/Cargo.toml crates/dovetail-gui/Cargo.toml crates/dovetail-mock/Cargo.toml; do
    if grep -q 'dovetail-tools' "$manifest"; then
        echo "check.sh: $manifest references dovetail-tools; UI clients must depend only on dovetail-api:" >&2
        exit 1
    fi
done

# AGENTS.md "How to work" 6: never add a dependency without stating why. Every external crate in
# [workspace.dependencies], and every direct non-workspace dependency of a member (dev and build
# included), needs a row in the dependency table of docs/implementation-plan.md.
plan_deps=$(awk -F'|' '
        /^\| Dependency \|/ { in_table = 1; next }
        in_table && !/^\|/ { exit }
        in_table { print $2 }
    ' docs/implementation-plan.md | grep -o '`[^`]*`' | tr -d '`' | sort -u)
declared=$(awk '
        /^\[/ {
            in_ws = ($0 == "[workspace.dependencies]")
            in_member = (FILENAME != "Cargo.toml" && $0 ~ /^\[(.*\.)?(dev-|build-)?dependencies\]$/)
            # Table form, [dependencies.foo]: count it whatever its keys say.
            if (FILENAME != "Cargo.toml" && match($0, /dependencies\.[^]]+\]$/))
                print substr($0, RSTART + 13, RLENGTH - 14)
            next
        }
        /^[A-Za-z0-9_-]+(\.workspace)?[[:space:]]*=/ {
            name = $0; sub(/[.[:space:]=].*/, "", name)
            if (in_ws || (in_member && $0 !~ /workspace[[:space:]]*=[[:space:]]*true/)) print name
        }
    ' Cargo.toml crates/*/Cargo.toml | grep -v '^dovetail' | sort -u)
missing=$(comm -23 <(echo "$declared") <(echo "$plan_deps"))
if [[ -n $missing ]]; then
    echo "check.sh: dependencies with no stated reason; add a row to the table in docs/implementation-plan.md:" >&2
    echo "$missing" >&2
    exit 1
fi

echo "check.sh: all checks passed"
