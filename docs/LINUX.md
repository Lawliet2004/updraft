# Updraft on Linux

Made for **KDE Plasma 6 on Wayland**, tested with Plasma 6.6.7 on Ubuntu 26.04.
GNOME, other Wayland desktops and X11 are not supported yet. There the app
starts, says so, and controls nothing.

## Build and install

```
sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev libasound2-dev \
    libpipewire-0.3-dev libclang-dev libgtk-layer-shell-dev \
    libayatana-appindicator3-dev
tools/speech-libs.sh
cd apps/desktop && npm ci && npx tauri build --bundles deb
sudo apt install ../../target/release/bundle/deb/Updraft_*.deb
```

Install the package, even to try it out. KDE tells only an installed app when
Ctrl, Alt or Meta is held down. Without it, the app notices these keys later.

## The first start

1. The settings open and explain what is sent to the provider.
2. Sign in with ChatGPT, or choose an API key or a server of your own. Simple
   commands such as "open kate", "scroll down" or "press ctrl+s" work without.
3. With the first command, **KDE asks once** whether the app may control the
   input and see the screen. Without this, nothing works. You can take it back in
   System Settings, under Application Permissions.

## Try it yourself (15 minutes)

Work from top to bottom. Stop at the first thing that is dangerous: a key that
stays down, or a click after a stop.

| Do this | It must |
|---|---|
| Ctrl+Alt+Space, "open kate", Enter | Open Kate and show the step |
| "type hello world" with Kate in front | Type it, and nothing else |
| "open kate", and move the mouse at once | Say "You have control" and wait |
| Ctrl+Alt+Enter after that | Go on |
| Press Esc twice during a task | Stop at once. Then type "abc": normal letters, no shortcut |
| Take a screenshot with Spectacle | Show no bar in it |
| End the screen sharing in the KDE panel during a task | Pause or fail, and click nothing |
| Lock the screen during a task | Pause or fail, and click nothing after unlocking |
| With two monitors: a task on each | Click and draw marks in the right place |
| Click the microphone, set it up, click "Start talking" and speak | Write what you said, and do it |
| Ask something, and talk while the answer is read out | Fall silent, and do what you said |
| Close the bar with Esc | Turn the microphone off (KDE shows it in the panel) |

## The automatic tests

They run in a separate, invisible KDE session with its own home folder. **They
never touch your desktop**, so you can go on working.

| Command | What it does |
|---|---|
| `tools/check.sh` | Unit tests and lints |
| `tools/linux-app-test.sh` | Plays a user in the real app: types into the bar, clicks, takes over, approves. First run `npx tauri build --debug --no-bundle` in `apps/desktop` |
| `tools/linux-app-test.sh voice` | Talks to the real app in a simulated room. Needs the models and recordings, see the top of the file |
| `tools/linux-talk-test.sh` | Measures how well talking over a reply works |
| `tools/linux-eval.sh` | The 40 tasks and 6 more in Kate and Dolphin, with real mouse and keyboard input |
| `tools/linux-session.sh <command>` | Runs any command in such a session |

## How it works

| Need | How | Rights |
|---|---|---|
| Move the mouse, type | Desktop portal, RemoteDesktop | Asked once by KDE |
| Pictures of the screen | The same portal, over PipeWire | The same question |
| Windows and pointer | A script in KWin | None |
| Text and buttons of a window | Accessibility (AT-SPI) | None |
| Hear you, but not itself | PipeWire, with its echo filter (`libspa-0.2-modules`) | None |
| Notice that you did something | KWin says *that* there was input, not what | None |

It never needs administrator rights, and never the `input` group.

## Known limits

- Firefox, Electron and GTK apps have not been tested.
- LibreOffice Calc takes about 0.4 s to read. Other tested apps take 25 to 50 ms.
- Chrome says only twice a second where things are. After scrolling there, the
  agent waits half a second before it clicks.
- [What can still go wrong](THREAT_MODEL.md#what-remains) has four points that
  are only about Linux.
