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

## 9. Pictures come from GDI, not from WGC or Desktop Duplication
The agent needs a picture only now and then, never a video. One `BitBlt` is
simpler and has no session to keep alive. Windows that are excluded from capture
are left out too. Rejected for now: WGC and DXGI. **Not yet compared on real
Windows**, which the spec asks for. Change it if pictures of some apps are black.

## 10. The input hooks run only during a task
Without a task there is nothing to stop, and a hook that is always on slows down
every key press and looks like a key logger.

## 11. One overlay window per monitor
A single window across monitors with different scaling is drawn in the wrong
size on one of them.

## 12. The history holds no request and no answer
Only step labels without typed text. A request often contains the private part.

## 13. Stable Tauri 2, npm, happy-dom, oxlint
Tauri 3 is still an alpha. The rest is the smallest set that does the job.

## 14. No tray icon on Linux
It needs a library that many systems do not have. The shortcut and a second
start of the app both open the bar.

## 15. Official ChatGPT marks, and no "disconnect" link
The button follows OpenAI's guidelines. They do not document an address for
disconnecting an app, so the app only names the place in the settings.

## 16. Addresses with more than 120 characters of extra text need approval
A shorter limit would ask on ordinary searches. The rest of the risk is written
down in the threat model.

## 17. Speech: sherpa-onnx, with Nemotron, Omnilingual ASR and Silero
The measurements are in `VOICE.md`. English misses the 350 ms target by about
50 ms, because the faster model makes far more mistakes (23% against 15%). The
owner's `reflow` was looked at first: it has no licence file, needs Python and
has no partial results. Its code was not used.

## 18. The speech library is pinned, and a DLL on Windows
The crate would download it without a check, so `tools/speech-libs.sh` does it
with a hash. The static Windows library uses another C runtime than Rust.

## 19. A second, small model listens for "stop"
The large model often misses a single short word.

## 20. Voice acts 700 ms after the last word, never before
Anything earlier could act on "click A" before "no wait, click B". While a task
runs, words that were heard but not understood pause it (push-to-talk only).

## 21. A spoken word can never approve anything
Someone else, or a video, could say "yes". Approving needs a click or a key.

## 22. No spoken answers in hands-free mode
The microphone would hear them as a request.

## 23. The speech model stays in memory while voice is on
Loading takes seconds. It uses about 960 MB, and nothing while voice is off.

## 24. Shortcuts and clicks are sent as one block
Before, a program that was ended in the middle of Ctrl+A left Ctrl down, and a
key that the user pressed at that moment became part of the shortcut.

## 25. The tasks run in an invisible Chrome, and also on the real screen
The spec asks for real apps with reset scripts. Pages with their own state are
the same on every computer, reset by themselves, and cannot harm anything. Five
more tasks use the real Notepad and Explorer on Windows. A scripted solver
proves that every task can be solved, without using anyone's allowance.

## 26. "Save draft" and "Save for later" need no approval
Section 10 asks for approval before a file is overwritten or something is sent.
These do neither. Only these exact names are free; a plain "Save" still asks.
The policy asks in some harmless cases as well, which `EVALS.md` counts.

## 27. A log file without content
A Windows app has no console, so a crash would leave no trace. The file holds
only our own messages, and only the place of a crash, because the text of a
crash can quote what was on the screen.

## 28. The installer is not signed
A certificate costs money and needs the owner's identity. Until then Windows
warns about the file.
