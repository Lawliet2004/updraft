# Handoff

## Done
- Core types, sign-in, providers and the probe, with tests on Linux.
- Windows code type-checks from Linux. It has **not** run on Windows.

## Open: Milestone 0 gate
Needs the owner's ChatGPT account:
1. `cargo run -p updraft-probe -- login`, then `status`, `refresh`.
2. `cargo run -p updraft-probe -- run`, then `bench`.
3. `cargo run -p updraft-probe -- logout`.
4. Repeat 1 and 3 on the Windows PC.

Then write `docs/CAPABILITIES.md` from `docs/capabilities.json`.

## Not checked
- CI is written but has never run, because nothing is pushed.
- The API-key route (no key was given).
