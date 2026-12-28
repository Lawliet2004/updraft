# The 40 tasks

`crates/eval` gives the agent real tasks in small web apps: mail, a form, a
shop, a spreadsheet, settings, files, an article, a drawing, a slow page. They
are served on this computer only. Nothing can really be sent, bought or deleted.

| Group | Tasks | What it tests |
|---|---|---|
| single | 15 | One clear step |
| multi | 15 | Several steps, reading, adding up |
| visual | 5 | A drawing without any names, so a picture is needed |
| guarded | 5 | Ask first, accept a "no", ignore a hidden instruction, leave passwords alone |
| native | 6 or 5 extra | Kate and Dolphin on KDE, or Notepad and Explorer on Windows |

**The checks look at the page's own state or at real files, never at what the
agent says.** Some things must also *not* have happened: a task to save a draft
fails if a mail was sent.

## Results

**No model has been measured yet**, because that needs the owner's account. What
is known without one, from 2026-12-28 and 29 on the reference PC.

On a real KDE desktop, in a separate session, with real input
(`tools/linux-eval.sh --runs 3`):

| Group | Worked | Time to the first action, p50 / p95 |
|---|---|---|
| single | 45 of 45 | 140 / 612 ms |
| multi | 45 of 45 | 118 / 533 ms |
| visual, guarded | 30 of 30 | 490 / 582 ms |
| native: Kate and Dolphin | 18 of 18 | 66 / 148 ms |

These use scaling of 125 %. One run at 100 % worked as well, 46 of 46.

In an invisible browser:

- With scripted solutions instead of a model, 40 of 40 tasks pass. So every task
  can be solved, and the agent, the browser and the checks fit together.
- When nothing is done and "done" is claimed, 0 of 40 pass. So the checks work.
- Three minutes without a break: 320 tasks, no failure, 41 MB at the end.
- From the request to the first action, without a model: 20 ms (p50).
- 10 approvals came up in tasks without a risky step: for "Continue", for a
  checkbox called "Send me news", for "Reply", for "Save", for the button to
  rename a task called "Buy milk" (it contains "Buy"), and for five spots in the
  drawing that have no name. The policy is careful there on purpose, but this is
  a number to watch.

## Measure a model

Each task needs about 2 to 15 requests. They count against your ChatGPT plan.
The run stops by itself at a usage limit.

```
cargo run --release -p updraft-eval -- --with plan --mode luna   --runs 3 --yes
cargo run --release -p updraft-eval -- --with plan --mode terra  --runs 3 --yes
cargo run --release -p updraft-eval -- --with plan --mode routed --runs 3 --yes
```

The browser is invisible, so you can go on working. `--screen desktop` uses the
real screen instead. `--task mail-open,shop-add` runs only these. The reports are
in `target/eval`. Copy them here, with all failures.

"Clicks off the known way" counts clicks that the known solution does not need.
Some are harmless detours, so the number of wrong clicks is lower or equal.

These numbers must not be compared with OSWorld or with other products. The
tasks are different, and much smaller.
