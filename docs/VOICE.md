# Voice: what was measured

Everything runs on the processor of the reference PC (Ryzen 5 7535HS), two
threads, under Linux. Measured on 2026-12-28 with
`crates/voice/examples/measure.rs`, which uses the same code as the app.
**Nobody has spoken to it yet.** The recordings are:

- *Real speech*: FLEURS (Google, CC BY 4.0), test split. These are read news
  sentences, longer and harder than commands. Fewer than 30 per language.
- *Synthetic commands*: `tools/voice-samples.py`, Piper voices. Seven English
  and two Hindi voices with a little noise.

## Recognisers

| Model | Test | Word errors | End of speech to settled words, p50 / p95 | Memory |
| --- | --- | --- | --- | --- |
| Nemotron 3.5 160 ms (chosen) | English, 12 real | 14.6% | 414 / 452 ms | 960 MB |
| | English, 30 synthetic commands | 14.3% | 403 / 452 ms | |
| | Hindi, 10 real | 12.2% | 407 / 443 ms | |
| | Hindi, 30 synthetic commands | 17.6% | 378 / 444 ms | |
| | Hindi and English mixed, 10 synthetic | 44.2% | 411 / 450 ms | |
| FastConformer CTC 80 ms | English, 21 real | 23.3% | 352 / 384 ms | 254 MB |
| | English, 30 synthetic commands | 20.3% | 352 / 401 ms | |
| Omnilingual 300M (Bengali) | Bengali, 8 real | 37.7% | 1604 / 2247 ms | 969 MB |

The target is 350 ms (p50) and 700 ms (p95).

- English and Hindi miss the p50 target by about 50 ms and meet the p95 target.
- Push-to-talk is slower: 513 / 572 ms (12 English commands). It listens for
  150 ms after the key is released, and the model then needs 320 ms of silence
  to finish the last word. With 160 ms it took 330 / 361 ms, but words lost
  their endings.
- Bengali misses both. It is marked as experimental in the settings. Many of
  its errors are spelling, which the language model can often still understand.
- Mixed Hindi and English is not good enough. English words come out in Hindi
  spelling or wrong. It is marked as experimental, too.
- English and Hindi use about half a second of work for a second of sound, only
  while someone speaks. Silence costs only the speech detector.

## "Click A, no wait, click B"

30 recordings with different voices, speeds, pauses (0 to 500 ms) and noise:
27 became "click B" on this computer, 3 went to the model with all the words,
**0 would have clicked A**.

## Saying "stop"

A single short word is the hardest case. Of 30 synthetic recordings:

| | noticed |
| --- | --- |
| Large model alone | 21 |
| Small stop-word model alone | 23 (all 20 of "Stop!" and "Stop it", 3 of 10 flat "Stop.") |
| Both, as in the app | 24 |

- The stop-word model reacts about 0.3 s after the word and uses 2% of one core.
- False alarms: 1 in 29 other commands, 0 in 27 real English and 20 real Hindi
  recordings (9 minutes).
- In push-to-talk, a task also pauses when words were spoken but not understood.
  In hands-free mode it does not, because any noise would do it.
- **Esc twice and the stop key do not depend on any of this.**

## Still to do

- 30 phrases per language spoken by the owner, on the reference PC with its own
  microphone, also under Windows. The gate of milestone 6 stays open until then.
- The time to open the microphone is not measured. The first word could be cut
  off if it is long.
