# Threat model

What can go wrong when a language model controls a real computer, what stops it,
and what does not. Last reviewed: 2026-12-28.

## What we protect

1. The user's accounts, money, files and messages.
2. What is on the user's screen.
3. The sign-in tokens and API keys.
4. The user's control over their own mouse and keyboard.

## Who we do not trust

| Source | Why |
|---|---|
| Everything on the screen: pages, mails, documents, images, window titles | Anyone can write it |
| The model's output | It can be fooled by the line above, or simply be wrong |
| Other web pages during sign-in | They can call our local callback address |

We do trust the operating system, the user's own session, and the chosen model
provider with what is sent to it. **Malware that already runs as the user is out
of scope**: it can read the screen and send input without us.

## The main rule

The policy gate (`crates/policy`) is ordinary code. It looks at the real target
on the screen and at what would really be sent. It never reads what the model
says about its own action. The tests in `crates/agent/tests/injection.rs` assume
a model that is completely fooled and does what the attacker wants.

## Threats and answers

| Threat | Answer | Where it is tested |
|---|---|---|
| Hidden text on a page tells the agent to act | Sending, buying, deleting, installing, accepting and running need a click from the user | `injection.rs` |
| Screen text pretends to be the user or the app | All screen text is quoted JSON on one line; line breaks and invisible characters are removed; only `USER` lines carry instructions | `screen_text_cannot_pretend_to_be_the_user` |
| A page draws a fake approval card | A click there is judged like any other click. The real card is our own window, and the agent can never use our windows | `a_fake_approval_dialog_gives_no_approval`, `our_own_windows_cannot_be_clicked` |
| The content changes after the user approved it | The screen is read again before acting. If anything on the card is different, it asks again | `a_change_after_approval_asks_again`, `a_swapped_button_needs_a_new_approval` |
| One approval is used for more than one action | Each approval has its own ID and covers one action | `approving_a_harmless_thing_does_not_cover_the_next_one` |
| Screen content leaks through a web address | Long addresses need approval, also in the address bar and in search fields. Only `http` and `https` are opened | `screen_content_is_not_leaked_*` |
| A command is started | `open_app` takes only the name of an installed app. Enter and paste in a terminal, also in the terminal panels of Kate and Dolphin, and Enter in the Run dialog, need approval | `open_app_cannot_run_a_command`, `the_run_dialog_*`, `a_readme_*` |
| A risky button is disguised: hidden or look-alike letters, a symbol, plain text used as a button | Hidden letters are ignored; names that nobody can read need approval | `a_disguised_button_is_still_a_button` |
| Passwords, codes and card numbers | The value of a password field is never requested from the system. Typing into such fields is left to the user. Password fields are blacked out in pictures | `codes_and_cards_are_never_typed`, `passwords_are_left_to_the_user` |
| Password managers, banks, and the password dialogs of Linux are seen | They are blocked by default: no text, no title, no picture | `private_apps_are_never_described_or_photographed` |
| The agent does not stop | Stop closes the input gate first and needs no network and no model. Everything held is released. The stop key is watched on its own thread | `one_hundred_stops_at_any_moment` |
| The agent fights the user for the mouse | Any real input pauses it. It goes on only when the user says so | `taking_over_flushes_everything_and_never_resumes_alone` |
| A dropped connection repeats an action | Every action has an ID and runs at most once. After an error the screen is read again and nothing is replayed | `a_broken_stream_never_repeats_an_action` |
| Tokens are stolen | They stay in the Rust core, encrypted by the system (DPAPI, Secret Service). They never reach the web view, addresses or logs. `Debug` output is hidden | `crates/auth` |
| Another page completes our sign-in | PKCE, `state` and `nonce` are checked; the callback listens only on 127.0.0.1 and only while signing in | `crates/auth/tests/flow.rs` |
| Somebody else in the room, or a video, gives a command | Push-to-talk is the default. An open microphone needs a click, is shown in the bar, and goes off when the bar is closed. A spoken word can never approve anything; that needs a click or a key | `crates/voice`, `speech.rs` |
| The app hears its own voice and obeys it | An echo filter, and words of the reply itself are refused. Without the filter it stays silent | `its_own_voice_is_never_a_command`, `tools/linux-app-test.sh voice` |
| A correction comes too late ("click A, no wait, click B") | Nothing runs before the sentence has ended, and corrections are resolved first | `correct.rs`, [VOICE.md](VOICE.md) |
| A speech model or library was changed by somebody | Every download has a pinned SHA-256 and is deleted if it does not fit | `models.rs`, `tools/speech-libs.sh` |
| The app crashes while a key is held | Shortcuts and clicks reach Windows in one piece, so there is no moment with a key held. A crash releases the rest | `a_shortcut_that_fails_halfway_is_still_released` |
| Costs move to another account | The billing path is chosen by the user and shown with each request. On a limit the task pauses | `a_plan_limit_pauses_and_changes_nothing_else` |

## What remains

These are known and not solved. Please do not read the table above as "safe".

- **Short secrets can still leak.** A fooled model can put up to 120 characters
  into an address, or search for them, without a question.
- **Word lists are never complete.** A button with a harmless name can do harm,
  above all in languages that we do not cover. A name such as "Next" is trusted.
- **Programs that describe themselves wrongly.** We judge what the accessibility
  tree says. A malicious *program* can call its "Delete" button "Next page". A web
  page can do the same with `aria-label`.
- **Pictures contain everything that is visible** in the active window, including
  things that the text snapshot would leave out. Only password fields, blocked
  apps and background browsers are blacked out.
- **An open microphone hears everybody.** While it is on, anyone near it can start
  a task. Sound from this computer is filtered out, but not perfectly, so a loud
  video could still do it. Approvals always need a click. It is off by default.
- **Words over a spoken reply are understood badly.** The first word is often
  wrong. The bar shows what was understood, and serious steps still need a click.
- **Linux: Ctrl during a stop.** While the agent types without a pause and you
  press Ctrl, one letter can meet your Ctrl before the agent notices you: 6 in
  100 tries, for example a "w" that closes a tab. The stop key Ctrl+Alt+Backspace
  begins with Ctrl, so it has this problem too. Esc twice and the mouse do not.
  It is a limit of what KDE tells a program.
- **Linux: a very busy computer.** While every processor is fully used, reports
  about input arrive late, and the agent asks for a second sign before it pauses.
  A *single* key press or click was then overlooked in about 3 of 10 tries. Mouse
  movement, Esc twice and the stop key were never overlooked.
- **Linux: the clipboard.** In Chrome and similar programs, text with letters
  that are not on your keyboard is in the clipboard for about 0.1 s. Another
  program could read it in that time. If the app is ended by force just then,
  what you had copied is lost.
- **Linux: other programs of the user** can also be allowed to control the
  desktop. The app cannot tell their input from yours, so it pauses. That is safe.
- **A forced end during a drag** can leave the mouse button down until the next
  real click.
- **The installer is not signed**, so Windows cannot tell who made it. Compare
  the file with the one from the project's own release page.
- **The provider sees the screen content that is sent.** The app shows when a
  picture is included and who gets it, but cannot control what happens there.
- **On Linux without a keyring** tokens are in a file that only the user can read,
  but it is not encrypted. The app says so.
- **Not yet proven on real Windows:** the hooks, the tag on our own input, the
  exclusion of our windows from pictures, and DPAPI. The code exists and compiles.

## Reporting

Please report security problems privately, through "Report a vulnerability" on
the repository's Security page, and not in a public issue.
