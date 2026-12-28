#!/usr/bin/env bash
# Runs a command inside a separate, invisible KDE desktop with its own home
# folder, message bus, sound and screen-sharing server. Nothing in it can see or
# touch the real desktop.
#
#   tools/linux-session.sh <command> [arguments]
#
# The permission dialog of the portal is answered in advance, but only in the
# permission store of this throw-away session.
set -euo pipefail
work=$(mktemp -d /tmp/updraft-lab-XXXXXX)
# Programs that are just ending can still write a file.
trap 'rm -rf "${work:?}" 2>/dev/null || { sleep 1; rm -rf "${work:?}"; }' EXIT
mkdir -m 700 "$work/run" "$work/home"
mkdir -p "$work/home/.config" "$work/home/.local/share/applications"
export APP=io.github.lawliet2004.updraft
# KWin tells about Ctrl, Alt and Meta only to the program in this entry.
program=${UPDRAFT_LAB_PROGRAM:-$(command -v "$1")}
if [ -n "${UPDRAFT_LAB_PACKAGE:-}" ]; then
    # An unpacked package brings its own entries, and they are part of the test.
    export PATH="$UPDRAFT_LAB_PACKAGE/usr/bin:$PATH"
    cp "$UPDRAFT_LAB_PACKAGE"/usr/share/applications/*.desktop "$work/home/.local/share/applications/"
else
    printf '[Desktop Entry]\nType=Application\nName=Updraft\nExec=%s\nX-KDE-Wayland-Interfaces=org_kde_kwin_keystate\n' \
        "$(realpath "$program")" \
        >"$work/home/.local/share/applications/$APP.desktop"
fi
printf '[Compositing]\nLatencyPolicy=Low\n' >"$work/home/.config/kwinrc"
export UPDRAFT_LAB="$work"
cat >"$work/start.sh" <<'START'
#!/usr/bin/env bash
libexec=/usr/libexec
kde=$(ls /usr/lib/*/libexec/xdg-desktop-portal-kde /usr/libexec/xdg-desktop-portal-kde 2>/dev/null | head -1)
dbus-update-activation-environment --all 2>/dev/null
pids=()
background() { "$@" >>"$UPDRAFT_LAB/services.log" 2>&1 & pids+=($!); }
background $libexec/at-spi-bus-launcher --launch-immediately
background $libexec/xdg-permission-store
sleep 0.4
gdbus call --session --dest org.freedesktop.impl.portal.PermissionStore \
    --object-path /org/freedesktop/impl/portal/PermissionStore \
    --method org.freedesktop.impl.portal.PermissionStore.SetPermission \
    kde-authorized true remote-desktop "$APP" '["yes"]' >/dev/null
gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' >/dev/null
background env QT_LOGGING_RULES="xdp-kde*=true" "$kde"
pgrep -f "^$libexec/xdg-desktop-portal\$" -s 0 >/dev/null || background $libexec/xdg-desktop-portal
sleep 0.6
[ -n "${UPDRAFT_LAB_SCALE:-}" ] && kscreen-doctor "output.1.scale.$UPDRAFT_LAB_SCALE" >/dev/null 2>&1
"$@" >"$UPDRAFT_LAB/out.log" 2>&1
echo $? >"$UPDRAFT_LAB/code"
kill "${pids[@]}" 2>/dev/null
START
chmod +x "$work/start.sh"
printf '%q ' "$work/start.sh" "$@" >"$work/line"
printf '#!/usr/bin/env bash\nexec %s\n' "$(cat "$work/line")" >"$work/session.sh"
chmod +x "$work/session.sh"
# The sound and video server must run before KWin. "policy" means that it only
# connects streams, and never opens the real sound cards or cameras.
cat >"$work/outer.sh" <<'OUTER'
#!/usr/bin/env bash
pipewire >>"$UPDRAFT_LAB/services.log" 2>&1 & a=$!
sleep 0.3
wireplumber -p policy >>"$UPDRAFT_LAB/services.log" 2>&1 & b=$!
"$@"
kill $a $b 2>/dev/null
OUTER
chmod +x "$work/outer.sh"
env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS -u XAUTHORITY -u SESSION_MANAGER \
    XDG_RUNTIME_DIR="$work/run" HOME="$work/home" XDG_CONFIG_HOME="$work/home/.config" \
    XDG_DATA_HOME="$work/home/.local/share" XDG_CACHE_HOME="$work/home/.cache" \
    XDG_CURRENT_DESKTOP=KDE XDG_SESSION_TYPE=wayland KDE_SESSION_VERSION=6 KDE_FULL_SESSION=true \
    QT_QPA_PLATFORM=wayland QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1 \
    timeout "${UPDRAFT_LAB_SECONDS:-60}" dbus-run-session -- "$work/outer.sh" kwin_wayland --virtual \
    --width "${UPDRAFT_LAB_WIDTH:-1280}" --height "${UPDRAFT_LAB_HEIGHT:-800}" \
    ${UPDRAFT_LAB_KWIN:-} --no-lockscreen --exit-with-session "$work/session.sh" \
    >"$work/kwin.log" 2>&1 || true
[ -n "${UPDRAFT_LAB_LOGS:-}" ] && { echo "--- kwin"; tail -25 "$work/kwin.log"; echo "--- services"; tail -25 "$work/services.log"; }
cat "$work/out.log"
exit "$(cat "$work/code" 2>/dev/null || echo 99)"
