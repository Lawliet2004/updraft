// Runs inside KWin. Tells Updraft about windows and the pointer, and keeps
// Updraft's own windows out of screen pictures. It never sees any content.
const SERVICE = "%SERVICE%";
const PID = %PID%;
const PATH = "/io/github/lawliet2004/updraft/KWin";
const NAME = "io.github.lawliet2004.updraft.KWin";

const rect = (r) => [r.x, r.y, r.width, r.height];
const here = (w) =>
  !w.minimized && !w.hidden && !w.deleted &&
  (w.onAllDesktops || w.desktops.length === 0 || w.desktops.indexOf(workspace.currentDesktop) >= 0);

function screens() {
  callDBus(SERVICE, PATH, NAME, "Screens", JSON.stringify(workspace.screens.map((s) => rect(s.geometry))));
}

function report() {
  const all = workspace.stackingOrder.filter(here).map((w) => ({
    id: String(w.internalId),
    title: w.caption,
    class: String(w.resourceClass),
    file: String(w.desktopFileName),
    pid: w.pid,
    frame: rect(w.frameGeometry),
    client: rect(w.clientGeometry),
    buffer: rect(w.bufferGeometry),
    scale: w.output ? w.output.devicePixelRatio : 1,
    active: w === workspace.activeWindow,
    popup: w.popupWindow || w.popupMenu || w.dropdownMenu || w.comboBox || w.tooltip,
    shell: w.desktopWindow || w.dock || w.notification || w.criticalNotification || w.onScreenDisplay,
  }));
  callDBus(SERVICE, PATH, NAME, "Windows", JSON.stringify(all));
}

// One change often comes with several others.
const soon = new QTimer();
soon.singleShot = true;
soon.interval = 0;
soon.timeout.connect(report);
const later = () => soon.start();

function follow(w) {
  if (w.pid === PID && !w.excludeFromCapture) w.excludeFromCapture = true;
  for (const change of [
    "activeChanged", "captionChanged", "clientGeometryChanged", "desktopsChanged",
    "frameGeometryChanged", "hiddenChanged", "minimizedChanged", "outputChanged",
    "stackingOrderChanged",
  ])
    if (w[change]) w[change].connect(later);
}

workspace.stackingOrder.forEach(follow);
workspace.windowAdded.connect((w) => { follow(w); later(); });
for (const change of ["windowRemoved", "windowActivated", "currentDesktopChanged"])
  workspace[change].connect(later);
workspace.cursorPosChanged.connect(() => {
  const p = workspace.cursorPos;
  callDBus(SERVICE, PATH, NAME, "Cursor", Math.round(p.x), Math.round(p.y));
});

workspace.screensChanged.connect(screens);
workspace.virtualScreenGeometryChanged.connect(screens);

screens();
const start = workspace.cursorPos;
callDBus(SERVICE, PATH, NAME, "Cursor", Math.round(start.x), Math.round(start.y));
report();
