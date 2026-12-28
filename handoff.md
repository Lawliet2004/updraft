# Handoff (2026-12-28)

All code for Windows is written. **No milestone gate has passed**, because every
one of them needs a real Windows PC or the owner's ChatGPT account.
"Works" below means tested on Linux, with a fake or invisible desktop.

| Milestone | Works | Still open |
|---|---|---|
| 0 Sign-in, probe | Sign-in, refresh and sign-out against a mock server | A real account: `probe login, status, refresh, run, bench, logout` |
| 1 Windows backend | Compiles. Stop: 100 trials on a fake desktop | Everything on real Windows |
| 2 Agent loop | Replayed answers, broken streams, live timeline | 10 tasks with a real model, three times |
| 3 Pictures, router | 40 of 40 tasks with scripted solutions | The same with Luna, Terra and both |
| 4 Policy | 19 policy tests and all injection tests | Nothing to build. Counts once milestone 2 is real |
| 5 Overlay, settings | The real app under Linux, in demo mode | Overlay, scaling and two monitors on Windows |
| 6 Voice | Recordings: 0 of 30 corrections clicked the wrong thing | A real microphone and voice; Bengali is too slow |
| 7 Installer | CI builds it, but CI has never run | Clean install; two hours without a leak |
| 8 Linux, macOS | Not started | X11 and Wayland, then macOS |

## Next steps, in this order
1. Owner, on any computer: `cargo run -p updraft-probe -- login`, then `run`.
   This answers what the plan can really do, and writes `docs/capabilities.json`.
2. Owner, on Windows: [docs/WINDOWS.md](docs/WINDOWS.md) from top to bottom.
3. Measure the models with the commands in [docs/EVALS.md](docs/EVALS.md).
4. Then decide: tune the prompt and router with real numbers, or start on Linux.

## Needs a decision from the owner
- Push to GitHub? Nothing has been pushed. The app links to
  `github.com/Lawliet2004/updraft`, which does not exist yet.
- A real name instead of "Updraft", and a certificate to sign the installer.

## Known problems
- The API-key route and other servers were never tried against a real one.
- Steering a running answer is used only if the probe proves that it works.
- The Secret Service (Linux) was tested only without a keyring.
- `docs/THREAT_MODEL.md` lists the risks that remain.
