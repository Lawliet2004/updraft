# Context

An open-source, real-time desktop agent: Rust core, Tauri 2 shell, React UI.
Windows 11 first, then Linux, then macOS. The full spec is the owner's build
prompt; decisions that differ from it are in `docs/DECISIONS.md`.

| Crate | What it holds |
|---|---|
| `core` | IDs, geometry, event bus, state machine, settings |
| `auth` | ChatGPT sign-in, refresh, sign-out, token storage |
| `providers` | Responses API over HTTP and WebSocket, replay, spend cap |
| `testkit` | Mock HTTP server, for tests only |
| `tools/probe` | Milestone 0 command-line tool |

Rules that are easy to break:
- Tokens stay in `auth` and `providers`. `Secret::expose` marks every use.
- Only the `Acting` state may send input.
- Plan usage and API keys never replace each other without a click.
