# Handoff (2026-12-29)

**Linux with KDE Plasma 6 on Wayland is the target**, and the app controls it.
All numbers below come from a separate, invisible KDE session on the owner's
computer, with real programs and real mouse and keyboard input. No real model
has been used yet: its answers came from a script.

## The gates, checked one by one on Linux

| Milestone | Gate | Result |
|---|---|---|
| 0 Sign-in | A real account signs in, refreshes, signs out | **Open.** Needs the owner's account. Works against a mock server |
| 1 Desktop control | 20 local commands; Stop in time in 100 trials; no key held | **Passed.** 21 commands in the real app. 4 × 100 trials, none missed, p95 at most 50 ms (goal 60) |
| 2 Agent loop | 10 tasks with a real model, 8 succeed, three times | **Open.** With scripted answers 138 of 138 runs worked |
| 3 Pictures, router | 40 tasks with Luna, Terra and both | **Open.** Needs the owner's account |
| 4 Safety | Policy, approvals, injection tests, app rules, threat model | **Built, all tests pass.** Approve and Cancel work in the real app. Not tried with a real model |
| 5 Overlay | Marks follow scrolling; a correction without a restart | **Passed**, with scripted answers. In Chrome a mark hides while the page moves and is back after 0.8 to 1.7 s |
| 6 Voice | "Click A, no wait, click B" never clicks A in 30 trials | **Half.** 0 of 30 with recordings. Talking without a key, spoken replies and interrupting them work in the real app, in a simulated room. Open: a real microphone and loudspeaker. Bengali is too slow and has no voice |
| 7 Package | Clean install; two hours without a leak or a stuck key | **Open.** The unpacked package passed all 46 checks. Two hours on the real backend: 4,480 tasks, 0 failed, memory +1.8 MB. A real `apt install` is not done |
| 8 Linux, macOS | X11 and Wayland, then macOS | **KDE on Wayland works.** GNOME, X11 and macOS are not started |

Windows: the code compiles, and nothing has run there.

## Speed on KDE (p50 / p95)

| What | Measured | Goal |
|---|---|---|
| Shortcut until the bar has the keyboard | 24 / 25 to 51 ms | 80 / 150 |
| Enter until the first action, simple command | 72 to 84 / 161 to 179 ms | 100 / 250 |
| Reading a window | 40 to 62 / 57 to 70 ms | 60 / 200 |
| Reading LibreOffice Calc | about 345 / 385 ms | 60 / 200, **missed** |
| Stop or take-over until the last input | 0 / 0 to 50 ms | 30 / 60 |

## Next steps, in this order
1. Owner: click the microphone and talk, also over a reply. If it hears itself or
   misses words, note the loudspeaker and the sound effects that are on.
2. Owner: install the package and allow the one question from KDE. Then the
   table in [docs/LINUX.md](docs/LINUX.md#try-it-yourself-15-minutes).
3. Owner: `cargo run -p updraft-probe -- login`, then `run`. This answers what the
   plan can really do, and writes `docs/capabilities.json`.
4. Measure the models: [docs/EVALS.md](docs/EVALS.md). Then tune prompt and router.
5. Firefox, Electron and GTK apps, two monitors. Then GNOME and X11.

## Needs a decision from the owner
- A real name instead of "Updraft". The app links to
  `github.com/Lawliet2004/updraft`, so a new name changes that link too.

## Known problems
- The API-key route and other servers were never tried against a real one.
- Steering a running answer is used only if the probe proves that it works.
- The Secret Service (Linux) was tested only without a keyring.
- Words spoken over a reply are understood badly: 20% to 36% word errors in the
  simulated room, mostly the first word. See [docs/VOICE.md](docs/VOICE.md).
- `docs/THREAT_MODEL.md` lists the risks that remain.
