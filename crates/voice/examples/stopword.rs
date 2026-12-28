//! Counts how often the stop word is noticed, and how soon after it was said.
//!
//!     cargo run --release -p updraft-voice --example stopword -- \
//!         <model folder> <silero_vad.onnx> <threshold> <list.tsv>...

use std::{path::Path, time::Instant};

use updraft_voice::{
    FRAME, RATE,
    engine::{Detector, SpeechDetector, StopWord},
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (model, vad) = (Path::new(&args[0]), Path::new(&args[1]));
    let threshold: f32 = args[2].parse().expect("a threshold");
    let stop = StopWord::load(model, threshold).expect("model");
    for list in &args[3..] {
        let text = std::fs::read_to_string(list).expect("list");
        let (mut with, mut without, mut noticed, mut wrong) = (0, 0, 0, 0);
        let (mut delays, mut sound, mut work) = (Vec::new(), 0.0, 0.0);
        for line in text.lines() {
            let (file, said) = line.split_once('\t').expect("a tab");
            let mut samples = read(Path::new(file));
            samples.extend(std::iter::repeat_n(0.0, RATE as usize));
            let mut detector = Detector::load(vad).expect("detector");
            let (mut ear, mut end, mut heard) = (stop.start(), 0, Vec::new());
            for (i, frame) in samples.as_chunks::<FRAME>().0.iter().enumerate() {
                if detector.is_speech(frame) {
                    end = i;
                }
                let start = Instant::now();
                if ear.hears_stop(frame) {
                    heard.push(i);
                }
                work += start.elapsed().as_secs_f64();
            }
            sound += samples.len() as f64 / f64::from(RATE);
            if said.to_lowercase().split(|c: char| !c.is_alphabetic()).any(|w| w == "stop") {
                with += 1;
                if let Some(at) = heard.first() {
                    noticed += 1;
                    delays.push((*at as i64 - end as i64) * 32);
                }
            } else {
                without += 1;
                wrong += usize::from(!heard.is_empty());
            }
        }
        delays.sort_unstable();
        println!(
            "threshold {threshold}: {:<14} noticed {noticed} of {with}, false alarms in {wrong} \
                 of {without} recordings ({sound:.0} s), delay p50 {:?} ms, last {:?} ms, \
                 work {:.3} s per second",
            Path::new(list).file_stem().unwrap_or_default().to_string_lossy(),
            delays.get(delays.len() / 2),
            delays.last(),
            work / sound,
        );
    }
}

fn read(path: &Path) -> Vec<f32> {
    let mut wav = hound::WavReader::open(path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    match wav.spec().sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().map(Result::unwrap).collect(),
        hound::SampleFormat::Int => {
            wav.samples::<i16>().map(|s| f32::from(s.unwrap()) / 32768.0).collect()
        }
    }
}
