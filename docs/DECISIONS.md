# Decisions

Newest last. Each entry says what, why, and what was rejected.

## 1. Build past Milestone 0 before its report (2026-12-28)
The owner asked for the whole project end to end. The spec says to stop after
Milestone 0. Work continues on parts that do not depend on the probe results.
Gates that need the owner's account or a Windows PC stay **open** until they
are really run. Rejected: calling a gate passed without evidence.

## 2. Built-in TLS on Windows, rustls elsewhere
SChannel uses the system certificate store and compiles no C, so the Windows
code can be type-checked from Linux. Rejected: rustls everywhere, because its
default crypto library needs a Windows C toolchain.

## 3. File locks from the standard library
`std::fs::File::lock` works across processes. Rejected: the `fs4` crate.

## 4. The refresh lock holds a token that could not be saved
Refresh tokens work once. If the disk refuses the new one, it stays in memory
and is saved before anything else. Rejected: failing and losing the session.

## 5. A wrong `state` does not end the sign-in
The listener answers 400 and keeps waiting, so another local page cannot cancel
a sign-in. It still ends after five minutes.

## 6. `earliest_refresh_at` is a hint
The token reply has this field, but the docs do not explain it. It only delays
an early refresh, and only while the token is still valid.

## 7. Event times are milliseconds, not `Instant`
The spec's `Event.at: Instant` cannot be sent to the UI or saved for evals. The
bus uses milliseconds since it started, from the same monotonic clock.

## 8. One client for every OpenAI-style route
Compatible servers are called through `/v1/responses` too. A server that only
has Chat Completions will not work. Not yet tested against a real one.
