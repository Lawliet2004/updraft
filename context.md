# Context

An open-source, real-time desktop agent: Rust core, Tauri 2 shell, React UI.
Linux with KDE on Wayland first, then Windows 11, then macOS. The full spec is the owner's build
prompt; decisions that differ from it are in `docs/DECISIONS.md`.

| Folder | What it holds |
|---|---|
| `crates/core` | IDs, geometry, event bus, state machine, settings |
| `crates/platform` | What an operating system must offer; input gate; user detection |
| `crates/platform-linux` | KDE: portal, KWin script, AT-SPI, clipboard, noticing the user |
| `crates/platform-windows` | UI Automation, `SendInput`, hooks, pictures |
| `crates/platform-fake` | A scripted desktop for tests |
| `crates/auth` | ChatGPT sign-in, refresh, sign-out, token and key storage |
| `crates/providers` | Responses API over HTTP and WebSocket, replay, spend cap |
| `crates/policy` | Decides: free, ask, leave to the user, or refuse |
| `crates/agent` | The loop: snapshot, model, policy, action, check |
| `crates/voice` | Microphone, echo filter, speech detection, recognition, corrections, spoken replies |
| `crates/eval` | 40 real tasks with checks, a scripted solver, reports |
| `crates/testkit` | Mock HTTP server, for tests only |
| `apps/desktop` | The app. `src-tauri` is the Rust side, `src` the windows |
| `tools/probe` | Signs in and finds out what the account can do |

One task, from start to end: `commands::start` → `Agent::submit` → `Runner`
reads the screen → `Router` picks a model → the answer is parsed while it
arrives → each action goes through `Policy::judge` → `Executor` sends it through
the `InputGate` → the screen is read again and checked → events go through the
`EventBus` to the windows.

Rules that are easy to break:
- Tokens stay in `auth` and `providers`. `Secret::expose` marks every use.
- Only the `Acting` state may send input. `InputGate` is the only way to do it.
- Plan usage and API keys never replace each other without a click.
- Labels in the timeline are made from the real action, never by the model.
- Nothing seen on the screen goes to the disk or into the log.
- Never try things out on the user's own desktop. Use `tools/linux-session.sh`.
- Our own panels have no title. That is how KWin's script recognises them.
- `apps/desktop/src/fixtures/events.json` is the format of the events. After a
  change, run the desktop tests with `UPDATE_FIXTURES=1`.

Commands:
- `tools/speech-libs.sh`: first, once. `tools/check.sh`: everything, 70 s.
- `tools/linux-session.sh <command>`: runs it in a separate, invisible KDE session.
- `tools/linux-app-test.sh`: plays a user in the real app, in such sessions.
- `tools/linux-eval.sh`: the tasks with real input, in such a session.
- `tools/smoke.sh`: the demo mode of the app in a virtual desktop.
- `cargo run -p updraft-eval`: the 40 tasks with scripted solutions.
- `tools/licences.py`: after a dependency changed.
