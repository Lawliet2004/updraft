#!/usr/bin/env bash
# Runs the evaluation tasks on the real Linux backend: an ordinary Chrome window
# and KDE programs in an isolated KDE session. Nothing touches the real desktop.
# Options go to the evaluation, for example: --runs 3
# Each group has its own session, so they can run at the same time.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q -p updraft-eval
program=$PWD/target/debug/updraft-eval
export UPDRAFT_LAB_SECONDS=${UPDRAFT_LAB_SECONDS:-100}
export UPDRAFT_LAB_WIDTH=1920 UPDRAFT_LAB_HEIGHT=1080 UPDRAFT_LAB_SCALE=${UPDRAFT_LAB_SCALE:-1.25}
out=$(mktemp -d)
trap 'rm -rf "${out:?}"' EXIT
groups=${GROUPS_TO_RUN:-single multi visual,guarded native}
for group in $groups; do
    (set +e
     tools/linux-session.sh "$program" --screen desktop --group "$group" \
         --out "$PWD/target/eval/linux-${group/,/-}" "$@" >"$out/$group" 2>&1
     echo $? >"$out/$group.code") &
done
wait
failed=0
for group in $groups; do
    echo "== $group"
    grep -vE '^$|^Saved' "$out/$group"
    [ "$(cat "$out/$group.code")" = 0 ] || failed=1
done
exit $failed
