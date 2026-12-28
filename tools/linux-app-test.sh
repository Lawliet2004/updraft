#!/usr/bin/env bash
# Starts the real app in an isolated KDE session and plays the user: types
# commands into the bar and checks what really happened. Nothing touches the
# real desktop. Build first:
#   (cd apps/desktop && npx tauri build --debug --no-bundle)
# To test a package instead, set UPDRAFT_LAB_PACKAGE to a folder where it was
# unpacked with "dpkg-deb -x".
#
# The part "voice" needs the models, and recordings of somebody who speaks:
#   UPDRAFT_LAB_SPEECH  a folder like "speech" in the data folder of the app
#   UPDRAFT_LAB_SPOKEN  a folder with scroll.wav, table.wav, copy.wav and stop.wav
# If the voice for replies is missing there, the test downloads it (129 MB).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q -p updraft-eval --example user
parts="edit view control model"
[ -z "${UPDRAFT_LAB_SPEECH:-}" ] || parts="$parts voice"
if [ $# = 0 ]; then
    # Each part has its own session, so they can run at the same time.
    out=$(mktemp -d)
    trap 'rm -rf "${out:?}"' EXIT
    for part in $parts; do
        (set +e; "$0" $part >"$out/$part" 2>&1; echo $? >"$out/$part.code") &
    done
    wait
    failed=0
    for part in $parts; do
        echo "== $part"
        cat "$out/$part"
        [ "$(cat "$out/$part.code")" = 0 ] || failed=1
    done
    exit $failed
fi
export UPDRAFT_REPO=$PWD
export UPDRAFT_LAB_PROGRAM=${UPDRAFT_LAB_PACKAGE:-}/usr/bin/updraft-desktop
[ -n "${UPDRAFT_LAB_PACKAGE:-}" ] || UPDRAFT_LAB_PROGRAM=$PWD/target/debug/updraft-desktop
export UPDRAFT_LAB_SECONDS=${UPDRAFT_LAB_SECONDS:-75}
export UPDRAFT_LAB_WIDTH=1920 UPDRAFT_LAB_HEIGHT=1080 UPDRAFT_LAB_SCALE=${UPDRAFT_LAB_SCALE:-1.25}
exec tools/linux-session.sh bash -c '
apps=$HOME/.local/share/applications
printf "one two" >"$HOME/notes.txt"
seq -f "Line %g of a long text" 1 400 >"$HOME/long.txt"
entry() { printf "[Desktop Entry]\nType=Application\nName=%s\nExec=%s\n%s\n" "$2" "$3" "${4:-}" >"$apps/$1.desktop"; }
entry slow "Slow Program" "sleep 20"
entry longtext "Long Text" "kate -n $HOME/long.txt"
entry browser "Test Browser" "$UPDRAFT_LAB/browser.sh %u" "MimeType=x-scheme-handler/http;x-scheme-handler/https;"
printf "#!/bin/sh\necho \"\$1\" >$UPDRAFT_LAB/opened\n" >"$UPDRAFT_LAB/browser.sh"
chmod +x "$UPDRAFT_LAB/browser.sh"
printf "[Default Applications]\nx-scheme-handler/http=browser.desktop\nx-scheme-handler/https=browser.desktop\n" >"$HOME/.config/mimeapps.list"
update-desktop-database "$apps" 2>/dev/null
# Saving must not add anything to the text.
printf "[KTextEditor Document]\nNewline at End of File=false\n" | tee "$HOME/.config/katerc" >"$HOME/.config/kwriterc"
mkdir -p "$UPDRAFT_LAB/data"
provider=
# A model that this test itself plays. See crates/eval/examples/user/model.rs.
[[ $0 = model || $0 = voice ]] && provider=", \"provider\": {\"kind\": \"open_ai_compatible\", \"base_url\": \"http://127.0.0.1:48611/v1\"}"
echo "{\"privacy_accepted\": true$provider}" >"$UPDRAFT_LAB/data/settings.json"
document=$HOME/notes.txt
if [ "$0" = voice ]; then
    . "$UPDRAFT_REPO/tools/linux-room.sh"
    mkdir "$UPDRAFT_LAB/data/speech"
    ln -s "$UPDRAFT_LAB_SPEECH"/* "$UPDRAFT_LAB/data/speech/"
    document=$HOME/long.txt
fi
kate "$document" >/dev/null 2>&1 &
sleep 1.5
UPDRAFT_DATA_DIR=$UPDRAFT_LAB/data UPDRAFT_LOG=debug NO_COLOR=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 \
    "$UPDRAFT_LAB_PROGRAM" >"$UPDRAFT_LAB/app.log" 2>&1 &
sleep 2.5
"$UPDRAFT_REPO/target/debug/examples/user" "$0"
code=$?
[ -n "${UPDRAFT_APP_LOG:-}" ] && cp "$UPDRAFT_LAB/app.log" "$UPDRAFT_APP_LOG-$0.log"
exit $code' "$1"
