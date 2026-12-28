#!/usr/bin/env bash
# Every check that can run on Linux, in parallel. Pass "quick" to skip the
# Windows type check.
set -uo pipefail
cd "$(dirname "$0")/.."
logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
names=()

lane() { # name, command...
    local name=$1
    shift
    names+=("$name")
    ("$@" >"$logs/$name" 2>&1; echo $? >"$logs/$name.code") &
}

tests() { # Builds once, then runs. Doc tests are not used in this project.
    cargo test -q --workspace --all-targets --no-fail-fast
}

windows() {
    # The auth tests need a C compiler for Windows, so CI runs them instead.
    export CARGO_TARGET_DIR=target/win
    rustup target list --installed | grep -q x86_64-pc-windows-msvc || return 1
    # Embedding the icon needs a Windows tool. Nothing is linked here, so a
    # stand-in that does nothing is enough.
    mkdir -p "$logs/bin"
    printf '#!/bin/sh\nexit 0\n' >"$logs/bin/llvm-rc"
    chmod +x "$logs/bin/llvm-rc"
    export PATH="$logs/bin:$PATH"
    cargo clippy -q --workspace --exclude updraft-auth --all-targets \
        --target x86_64-pc-windows-msvc -- -D warnings &&
        cargo clippy -q -p updraft-auth --target x86_64-pc-windows-msvc -- -D warnings
}

linux() {
    CARGO_TARGET_DIR=target/clippy cargo clippy -q --workspace --all-targets -- -D warnings
}

ui() {
    cd apps/desktop || return 1
    [ -d node_modules ] || npm ci --no-fund --no-audit || return 1
    ../../tools/licences.py --check || return 1
    npx tsc --noEmit && npm run -s lint && npx vitest run
}

# Each is fetched once, and its hash is checked.
tools/speech-libs.sh linux && tools/speech-libs.sh windows || exit 1

# The app embeds the built pages, so they must exist before it compiles.
[ -f apps/desktop/dist/index.html ] || (cd apps/desktop && npm ci && npm run build) || exit 1

lane fmt cargo fmt --all --check
lane ui ui
lane tests tests
lane clippy linux
[ "${1:-}" = quick ] || lane windows windows
wait

failed=0
for name in "${names[@]}"; do
    if [ "$(cat "$logs/$name.code")" = 0 ]; then
        echo "ok      $name"
    else
        echo "FAILED  $name"
        tail -n 60 "$logs/$name"
        failed=1
    fi
done
grep -hE '^test result' "$logs/tests" |
    awk '{ p += $4; f += $6; i += $8 } END { print p " tests passed, " f " failed, " i " ignored" }'
exit $failed
