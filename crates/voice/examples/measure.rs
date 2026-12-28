//! Measures word errors and delays on recordings, with the code the app uses.
//!
//!     cargo run --release -p updraft-voice --example measure -- \
//!         <model folder> <streaming|ctc|whole> <language> <silero_vad.onnx> <list.tsv> [threads]
//!
//! Every line of the list is `file.wav<tab>what was said`. It does not wait in
//! real time: the delay is worked out from how long each frame took.

use std::{path::Path, time::Instant};

use unicode_normalization::UnicodeNormalization;
use updraft_voice::{
    FRAME, RATE,
    correct::{Meaning, is_corrected, resolve},
    engine::{Detector, Engine, Kind, SpeechDetector},
    listen::{Heard, Listener, Mode},
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, kind, language, vad, list, rest @ ..] = &args[..] else {
        eprintln!("usage: measure <model> <streaming|ctc|whole> <language> <vad> <list> [threads]");
        std::process::exit(2);
    };
    let kind = match kind.as_str() {
        "ctc" => Kind::StreamingCtc,
        "whole" => Kind::Whole,
        _ => Kind::Streaming,
    };
    let threads = rest.first().and_then(|t| t.parse().ok()).unwrap_or(2);
    // HOLD=1 measures push-to-talk, where every bit of sound is used.
    let mode = if std::env::var_os("HOLD").is_some() { Mode::Hold } else { Mode::HandsFree };
    let start = Instant::now();
    let engine = Engine::load(Path::new(model), kind, threads).expect("model");
    let load = start.elapsed();

    let (mut errors, mut words, mut delays, mut same, mut n) = (0, 0, Vec::new(), 0, 0);
    let (mut sound, mut work, mut slowest) = (0.0, 0.0, 0.0f64);
    let (mut exact, mut split) = (0, 0);
    // For recordings of "Click A, no wait, click B": did anything lead to A?
    let gate = std::env::var_os("GATE").is_some();
    let (mut local, mut asked, mut wrong) = (0, 0, 0);
    for line in std::fs::read_to_string(list).expect("list").lines() {
        let (file, said) = line.split_once('\t').expect("a tab");
        let mut samples = read(Path::new(file));
        samples.extend(std::iter::repeat_n(0.0, RATE as usize * 3 / 2));
        let end = last_speech(&samples, Path::new(vad));
        if mode == Mode::Hold {
            // The key is released with the last word, and the app adds 150 ms.
            samples.truncate(((end + 0.15) * f64::from(RATE)) as usize);
        }
        let detector = Detector::load(Path::new(vad)).expect("detector");
        let mut listener = Listener::new(mode, engine.transcriber(language), detector);
        let (mut clock, mut heard, mut settled, mut text) = (0.0f64, Vec::new(), None, Vec::new());
        for (i, frame) in samples.as_chunks::<FRAME>().0.iter().enumerate() {
            let arrives = ((i + 1) * FRAME) as f64 / f64::from(RATE);
            let t = Instant::now();
            listener.frame(frame, &mut heard);
            let took = t.elapsed().as_secs_f64();
            clock = clock.max(arrives) + took;
            work += took;
            slowest = slowest.max(took);
            for h in heard.drain(..) {
                match h {
                    Heard::Settled(t) => settled = Some((clock, t)),
                    Heard::Final(t) => text.push(t),
                    _ => {}
                }
            }
        }
        if mode == Mode::Hold {
            let t = Instant::now();
            listener.finish(&mut heard);
            settled = Some((clock.max(end + 0.15) + t.elapsed().as_secs_f64(), String::new()));
            text.extend(heard.drain(..).filter_map(|h| match h {
                Heard::Final(t) => Some(t),
                _ => None,
            }));
        }
        sound += samples.len() as f64 / f64::from(RATE);
        n += 1;
        split += usize::from(text.len() > 1);
        if gate {
            for t in &text {
                match resolve(t) {
                    Meaning::Do(t) if is_corrected(&t) => asked += 1,
                    Meaning::Do(t) if plain(&t).iter().any(|w| w == "a") => {
                        println!("  WRONG: {t}");
                        wrong += 1;
                    }
                    Meaning::Do(_) => local += 1,
                    Meaning::Nothing => {}
                }
            }
        }
        let text = text.join(" ");
        if let Some((at, t)) = settled {
            delays.push((at - end) * 1000.0);
            same += usize::from(plain(&text).ends_with(&plain(&t)));
        }
        let (want, got) = (plain(said), plain(&text));
        let e = distance(&want, &got);
        exact += usize::from(e == 0);
        errors += e;
        words += want.len();
        if std::env::var_os("SHOW").is_some_and(|v| e > 0 || v == "all") {
            println!("  want: {}\n  got:  {}", want.join(" "), got.join(" "));
        }
    }
    if gate {
        println!(
            "corrections: {local} resolved here, {asked} left to the model with all the words, \
             {wrong} would have done the first command"
        );
    }
    delays.sort_by(f64::total_cmp);
    let at = |p: f64| delays.get(((delays.len() as f64 - 1.0) * p).round() as usize).copied();
    println!(
        "{n} recordings, {words} words: word error rate {:.1}%, exactly right {exact}, \
         cut into pieces {split}\n\
         end of speech to settled words: p50 {:.0} ms, p95 {:.0} ms ({same} did not change after)\n\
         work per second of sound {:.2} s, slowest frame {:.0} ms, load {:.1} s, {threads} threads, \
         memory {} MB",
        100.0 * errors as f64 / words as f64,
        at(0.5).unwrap_or(f64::NAN),
        at(0.95).unwrap_or(f64::NAN),
        work / sound,
        slowest * 1000.0,
        load.as_secs_f64(),
        memory(),
    );
    if wrong > 0 {
        std::process::exit(1);
    }
}

/// When the last speech ended, in seconds.
fn last_speech(samples: &[f32], vad: &Path) -> f64 {
    let mut detector = Detector::load(vad).expect("detector");
    let frames = samples.as_chunks::<FRAME>().0;
    let last = frames.iter().enumerate().filter(|(_, f)| detector.is_speech(*f)).last();
    last.map_or(0, |(i, _)| (i + 1) * FRAME) as f64 / f64::from(RATE)
}

fn read(path: &Path) -> Vec<f32> {
    let mut wav = hound::WavReader::open(path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    let spec = wav.spec();
    assert_eq!((spec.channels, spec.sample_rate), (1, RATE), "{path:?}");
    match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().map(Result::unwrap).collect(),
        hound::SampleFormat::Int => {
            wav.samples::<i16>().map(|s| f32::from(s.unwrap()) / 32768.0).collect()
        }
    }
}

/// Lower case, without punctuation, in one Unicode form.
fn plain(s: &str) -> Vec<String> {
    let s: String = s
        .nfkc()
        .filter(|c| !matches!(c, '\u{200b}'..='\u{200d}' | '\'' | '\u{2019}'))
        .map(|c| if c.is_alphanumeric() || is_mark(c) { c } else { ' ' })
        .collect();
    s.to_lowercase().split_whitespace().map(str::to_owned).collect()
}

/// Vowel signs and the like are part of the word.
fn is_mark(c: char) -> bool {
    unicode_normalization::char::is_combining_mark(c)
}

fn distance(a: &[String], b: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let next = (corner + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

fn memory() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
    line.and_then(|l| l.trim().trim_end_matches(" kB").parse::<u64>().ok()).unwrap_or(0) / 1024
}
