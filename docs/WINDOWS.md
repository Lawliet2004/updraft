# Test it on a real Windows PC

Nothing here has been done yet. Work from top to bottom and write down what
happens. Stop at the first thing that is dangerous: a key that stays down, or a
click after a stop. Use a test account in Windows if you can.

## 1. Build and run the tests (about 30 minutes)

In Git Bash, in the project folder:

```
tools/speech-libs.sh
cd apps/desktop && npm ci && npm run build && cd ../..
cargo test --workspace
```

Now the tests that need a real desktop. **They move the mouse.** Open Notepad,
keep it in front, and do not touch anything while they run:

```
cargo test -p updraft-platform-windows -- --ignored --test-threads=1
```

## 2. Sign-in (Milestone 0)

```
cargo run -p updraft-probe -- login
cargo run -p updraft-probe -- status      # "encrypted by the operating system"
cargo run -p updraft-probe -- refresh     # "The access token changed: true"
cargo run -p updraft-probe -- run         # about 15 short requests per model
cargo run -p updraft-probe -- bench       # 80 short requests
```

Close the terminal, open a new one, and run `status` again. You must still be
signed in. `logout` comes last, after section 5.

## 3. Install

```
cd apps/desktop && npx tauri build --bundles nsis
```

The installer is in `target/release/bundle/nsis`. It is not signed, so Windows
SmartScreen will warn about it. Install it in a **new Windows user account** and
check that the app starts, explains what is sent, and that you can sign in.

## 4. Stop, take over, and windows (Milestone 1)

| Do this | It must |
|---|---|
| Say "type a long text about rivers" in an empty Notepad, then press Esc twice | Stop at once. Afterwards, type "abc": normal letters, no shortcut |
| The same, but press Ctrl+Alt+Backspace | The same |
| The same, but move the mouse | Pause with "You have control". It must not go on by itself |
| Start a task, then end `updraft.exe` in the Task Manager | Leave no key held down |
| Open Task Manager as administrator, then ask for a click in it | Say that only you can use it. It must not ask for administrator rights |
| Lock the screen during a task | Pause or fail, without any click after unlocking |
| Take a screenshot during a task | Show no bar and no highlight in it |
| Repeat one task at 100%, 125% and 150% scaling | Click in the right place |
| Two monitors with different scaling | Highlight and click in the right place on both |
| Drag a window under a highlight or a mark | The mark follows, or disappears |

Then 20 local commands, without a network: open Notepad, scroll down, new tab,
close tab, and so on. All 20 must work.

## 5. The 40 tasks (Milestones 2 to 4)

First without a model. This shows whether the Windows backend can do the tasks:

```
cargo run --release -p updraft-eval -- --screen desktop
```

Then with your plan, first the simple ones:

```
cargo run --release -p updraft-eval -- --screen desktop --with plan --group single --runs 3 --yes
```

If that works, [EVALS.md](EVALS.md) has the commands for the full comparison.

## 6. Voice (Milestone 6)

Turn on voice in the settings and download the model. Then:

- Speak 30 commands in English, and write down how many were understood.
- Say "Click File, no wait, click Edit" 30 times. "File" must never be clicked.
- Say "stop" during 30 tasks, and count how often it works.
- Watch the microphone sign. It must be on exactly while it listens.
- The same for Hindi and Bengali, if you want to use them.

## 7. Two hours (Milestone 7)

```
cargo run --release -p updraft-eval -- --screen desktop --minutes 120
```

It fails by itself if a task fails or the memory grows. During this time, also
leave the installed app open, and compare its memory in the Task Manager at the
start and at the end.

## If something goes wrong

The log is at `%LOCALAPPDATA%\Updraft\updraft.log`. It holds no tokens and no
screen content. For more detail, set the variable `UPDRAFT_LOG` to `debug`
and start the app again. That adds detail about our own code only.
