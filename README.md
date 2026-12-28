# Updraft

An open-source agent for your desktop. Type or say what you want. It reads the
screen, clicks, types and scrolls, and shows every step while it happens. You
can stop it, correct it or take over at any moment.

"Updraft" is a placeholder name.

**It runs on Linux with KDE Plasma 6 (Wayland).** See
[docs/LINUX.md](docs/LINUX.md).

> **Status: early.** On KDE it is tested with real apps and real input, but in a
> separate test session and with scripted answers. **No real model has been
> measured yet.** The code for Windows 11 compiles, but has never run on Windows.
> [handoff.md](handoff.md) lists what is proven and what is not.

## What it does

- **You see what it does.** Each step in the list is made from the action that
  was really sent, not from what the model says.
- **You stay in control.** Esc twice stops it. Touching the mouse or keyboard
  pauses it, and it goes on only when you say so.
- **It asks before anything serious**: sending, buying, deleting, installing,
  accepting terms, saving over files. Passwords, codes and card numbers are
  always left to you.
- **Your choice of model**: your ChatGPT plan, an OpenAI API key, or a server
  that speaks the same Responses API, also on your own computer.
- **Talk with it, for free.** Click the microphone and speak. Replies are read
  out, and you can interrupt them. All of it runs on your computer: no sound is
  sent or saved, and only the text is used. It is not the voice of ChatGPT, which
  OpenAI does not offer to other apps.
- **No telemetry, and no server of ours.**

## Use it

| Keys | What they do |
|---|---|
| Ctrl+Alt+Space | Open the bar |
| Esc twice, or Ctrl+Alt+Backspace | Stop everything |
| Ctrl+Alt+Enter | Continue after a pause |
| Microphone in the bar | Set up voice, then talk without holding a key |
| Ctrl+Alt+V (hold) | Talk only while it is held |

All of them can be changed in the settings.

**What is sent to the model provider:** your request, and the text of the window
in front. A picture of that window is sent only when the text is not enough, and
the bar shows when that happens. Password managers and banking sites are blocked
by default, and you can set a rule for every app.

**What is stored on your computer:** settings, the encrypted sign-in, a list of
past steps without the text that was typed (can be turned off), and a small log
without private content. Nothing that was seen on the screen is saved.

Please read [what can still go wrong](docs/THREAT_MODEL.md#what-remains) before
you use it with anything important.

## Build it

You need Rust, Node 24 and Git. [docs/LINUX.md](docs/LINUX.md) lists the
libraries for Linux. On Windows you also need the Visual Studio C++ build tools,
and Git Bash for the first script.

```
tools/speech-libs.sh                         # once: the speech library
cd apps/desktop && npm ci
npx tauri build --bundles deb                # Linux package
npx tauri build --bundles nsis               # Windows installer
```

`tools/check.sh` runs the unit tests and lints.

| Document | What is in it |
|---|---|
| [context.md](context.md) | How the code is organised |
| [docs/LINUX.md](docs/LINUX.md) | Install and test it on KDE |
| [docs/WINDOWS.md](docs/WINDOWS.md) | How to test it on a real Windows PC |
| [docs/EVALS.md](docs/EVALS.md) | The 40 test tasks, and how to measure a model |
| [docs/VOICE.md](docs/VOICE.md) | Voice measurements |
| [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md) | Risks and answers |
| [docs/DECISIONS.md](docs/DECISIONS.md) | Why things are as they are |

## Licence

Apache-2.0. The software inside the app is listed in
[THIRD_PARTY.txt](THIRD_PARTY.txt).

This project is not affiliated with or endorsed by OpenAI. ChatGPT and OpenAI
are trademarks of OpenAI. Their marks appear only on the sign-in button and in
messages about usage.
