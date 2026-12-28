#!/usr/bin/env bash
# Spoken replies in a simulated room, inside an isolated session: what the
# "loudspeaker" plays reaches the "microphone" with reverberation, and somebody
# talks over it. Nothing comes out of the real loudspeaker.
#
#   tools/linux-talk-test.sh <voice> <recogniser> <silero_vad.onnx> <stop word> <list.tsv>
#
# ECHO: how loud the reply arrives (1 is as loud as it is played). USER: how loud
# the person is. TALK: another build of the program, to compare two.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -z "${TALK:-}" ]; then
    cargo build -q --release -p updraft-voice --example talk
    TALK=target/release/examples/talk
fi
TALK=$(realpath "$TALK")
export TALK
args=()
for a in "$@"; do args+=("$(realpath "$a")"); done
export UPDRAFT_REPO=$PWD UPDRAFT_LAB_SECONDS=${UPDRAFT_LAB_SECONDS:-100}
export ECHO=${ECHO:-0.5} USER_LEVEL=${USER_LEVEL:-0.7}
exec tools/linux-session.sh bash -c '
cd "$UPDRAFT_LAB"
. "$UPDRAFT_REPO/tools/linux-room.sh"
export PLAY="pw-play --target room --volume $USER_LEVEL"
"$TALK" room "$@" 2>&1' talk "${args[@]}"
