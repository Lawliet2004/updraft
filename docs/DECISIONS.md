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

## 22. No spoken answers in hands-free mode without an echo filter
The microphone would hear them as a request. Since Decision 41 Linux has a
filter. If it cannot start, replies stay silent and the bar says why.

## 23. The speech model stays in memory while voice is on
Loading takes seconds. It uses about 960 MB, and nothing while voice is off.

## 24. Shortcuts and clicks are sent as one block
Before, a program that was ended in the middle of Ctrl+A left Ctrl down, and a
key that the user pressed at that moment became part of the shortcut.

## 25. The tasks run in an invisible Chrome, and also on the real screen
The spec asks for real apps with reset scripts. Pages with their own state are
the same on every computer, reset by themselves, and cannot harm anything. More
tasks use real programs: Kate and Dolphin on KDE, Notepad and Explorer on
Windows. A scripted solver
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

## 29. Linux first (2026-12-28)
The spec says Windows first. The owner uses Linux and asked for Linux now, so
KDE Plasma on Wayland, which is the owner's desktop, is the first target. The
Windows code stays and still compiles. GNOME, X11 and macOS come later.

## 30. Input and pictures through the desktop portal
The portal is the official way on Wayland, and the user allows it in a dialog of
the system. Rejected: `/dev/uinput` and the `input` group. They need rights that
let every program of the user read every key, also outside of a task.

## 31. A script in KWin tells about windows and the pointer
Wayland tells a program nothing about other windows. KWin's own scripting does,
without extra rights. It also keeps our windows out of pictures.

## 32. The user is noticed without reading any key
KWin says only *that* there was input, not what. Input right after our own is not
the user's, so letters are sent in short bursts with gaps to listen in. KWin also
tells an installed app if Ctrl, Alt or Meta is down, but never a letter.
Rejected: reading the keyboard directly, for the reason in 30.

## 33. The bar and the marks are layer-shell panels
An ordinary Wayland window cannot stay on top, choose its place, or leave the
focus where it is. The library `gtk-layer-shell` is called directly, because its
Rust package belongs to another GTK version than Tauri.

## 34. Some letters are pasted into Chrome
KDE types a letter that is not on the keyboard with a key that Chrome and all
programs built on it ignore. "López" became "Lpez". Such text goes through the
clipboard, only in those programs and only for lines that need it. What the user
had copied is kept in memory and is back about 0.1 s later. The text is marked as
private, so KDE's clipboard history does not keep it. Rejected: writing through
accessibility, which Chrome does not offer.

## 35. One wheel step depends on the version of KDE
The portal of Plasma 6.6 to 6.8 takes "one step" as one pixel. Newer ones do not.
The app asks KWin for its version instead of guessing.

## 36. An unclear sign of the user needs a second one
On a busy computer KWin reports our own input so late that it looks like the
user's. The agent took that for a take-over in 29 of 120 rounds. Now an unclear
report only stops the sending, and a second sign within a quarter of a second
decides. How late a report may be is measured all the time. Result: no false
take-over in 120 rounds, and none overlooked on an idle computer.

## 37. The bar steps aside
It is at the top of the screen, over the address field of a browser. When the
agent needs a place under it, the bar moves away and returns after the task.
Rejected: clicking through the bar, because then nobody sees what is clicked.

## 38. After scrolling in Chrome, the agent waits
Chrome reports the first movement at once and the next one only about 0.5 s
later. A click in between could hit something else. So the agent waits for the
true place in Chrome and programs built on it, and marks are hidden until then.

## 39. No AppImage
KDE gives an app its rights by its installed menu entry, which an AppImage does
not have. The `.deb` brings one for the menu and one for the portal.

## 40. Talking is free and local, not the voice of ChatGPT (2026-12-29)
The owner wanted the voice conversation that ChatGPT Plus has. OpenAI gives the
plan to other apps only through the Responses API, which takes text and pictures.
Its voice needs a paid API key. The owner chose the free way: the app listens and
speaks with models on this computer, and the plan is used for the thinking.

The microphone is always in the bar. The first click explains what will happen and
names the size. Only then are hands-free mode and spoken replies turned on. The
defaults in the settings stay "off" and push-to-talk.

## 41. The microphone does not hear the app itself
While a reply is read out, the user can interrupt it by speaking. The app loads
PipeWire's echo filter (WebRTC) into itself, only while the microphone stays open,
and changes no setting of the system. Its noise and transient suppression are off:
with them 57% of the words over a reply were wrong, without them 41% and 43% in two
runs (12 commands, loud echo, so this is a hint and no proof). Rejected: a filter of our own, and stopping to listen during a reply.

If somebody speaks over a reply and only words of that reply are understood, the
app asks to say it again instead of obeying itself.

## 42. The voice for replies runs in the core
The web view of Linux has no speech output, so "Read replies out loud" never
worked there. Supertonic 3 (129 MB, English and Hindi among 31 languages) reads
them out. It has no Bengali. Its code is MIT and its model OpenRAIL-M, a licence
that restricts some uses. The app shows its name before the download. Rejected:
Piper, which needs espeak-ng, a GPL library.

Simple commands such as "scroll down" get no spoken answer when they worked.

## 43. Closing the bar turns the microphone off
Without the bar nobody could see that it is on. And when no sound has come from it
for three seconds, because it was pulled out or the sound server ended, the bar
does not say "on" any more. When it sends nothing but zeros, the bar asks whether
it is muted.
