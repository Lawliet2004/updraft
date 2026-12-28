#!/usr/bin/env bash
# Starts the real app in demo mode inside a virtual, isolated KWin session and
# checks that a whole task runs: windows open, pages load and may call their
# commands, the task stops at the approval, and nothing panics.
# Build first: (cd apps/desktop && npx tauri build --debug --no-bundle --features demo)
set -euo pipefail
cd "$(dirname "$0")/.."
app=$PWD/target/debug/updraft-desktop
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -m 700 "$work/run" "$work/home" "$work/data"
echo '{"privacy_accepted": true, "model": {"kind": "specific", "slug": "gpt-6-luna"}}' >"$work/data/settings.json"
cat >"$work/start.sh" <<START
#!/bin/sh
export HOME=$work/home UPDRAFT_DATA_DIR=$work/data UPDRAFT_LOG=debug
export UPDRAFT_DEMO_REQUEST="tell Asha that Friday works" WEBKIT_DISABLE_DMABUF_RENDERER=1 NO_COLOR=1
timeout 14 $app >$work/app.log 2>&1
START
chmod +x "$work/start.sh"
env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS \
    XDG_RUNTIME_DIR="$work/run" HOME="$work/home" \
    timeout 25 dbus-run-session -- kwin_wayland --virtual --width 1280 --height 800 \
    --no-lockscreen --exit-with-session "$work/start.sh" >"$work/kwin.log" 2>&1 || true

cat "$work/app.log"
fail() { echo "SMOKE TEST FAILED: $1"; exit 1; }
grep -q 'panicked' "$work/app.log" && fail "the app panicked"
[ -s "$work/data/updraft.log" ] || fail "there is no log file"
grep -qi 'asha\|friday' "$work/data/updraft.log" && fail "the log file holds text from the task"
grep -q 'not allowed' "$work/app.log" && fail "a window called a command that it may not use"
heights=$(grep -c 'the bar is' "$work/app.log" || true)
[ "$heights" -ge 3 ] || fail "the bar did not draw the task (it changed its height $heights times)"
grep -q 'needs_approval\|NeedsApproval' "$work/app.log" || fail "the task did not reach the approval"
echo "smoke test passed"
