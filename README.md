# Updraft

An open-source desktop agent that you can watch, interrupt and correct while it
works. "Updraft" is a placeholder name.

**Status: early development. There is no usable app yet.** See
[handoff.md](handoff.md) for what works today.

## Try the probe

The probe signs in with ChatGPT and records what your account can do.

```
cargo run -p updraft-probe -- login
cargo run -p updraft-probe -- run
cargo run -p updraft-probe -- bench
cargo run -p updraft-probe -- logout
```

`run` sends about 15 short requests per model and `bench` sends 80 in total.
Both use your ChatGPT plan's allowance, and both stop at the first usage limit.

## Licence

Apache-2.0. Not affiliated with OpenAI.
