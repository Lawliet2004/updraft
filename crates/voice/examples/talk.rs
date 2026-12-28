//! Tries out spoken replies with the code the app uses.
//!
//!     talk speed <voice folder> [out folder]
//!         How long it takes until the first sound, on this computer.
//!     talk room <voice folder> <recogniser> <silero_vad.onnx> <stop word> <list.tsv>
//!         Reads a long reply out, again and again. Each time a recording from the
//!         list is played over it, with the command in $PLAY. Prints when the
//!         reply fell silent and what was understood. With $QUICK it leaves out the
//!         same recordings in silence. See tools/linux-talk-test.sh.

use std::{
    path::PathBuf,
    process::Command,
    sync::mpsc::channel,
    time::{Duration, Instant},
};

use updraft_voice::{
    engine::Kind,
    listen::{Heard, Mode},
    mic::Microphone,
    speak::{Reader, Speaker, SpeakerEvent, language_of, sentences},
    voice::{Config, Voice, VoiceEvent},
};

const REPLY: &str = "I looked at the three hotels near the station. The first one costs \
    ninety euros and has free breakfast. The second one is cheaper, but it has no lift, and \
    the reviews say that the rooms are noisy. The third one is fully booked on Friday. I would \
    take the first one, because it is quiet and close to the river.";

#[derive(Debug)]
enum Event {
    Voice(VoiceEvent),
    Speaker(SpeakerEvent),
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = |i: usize| PathBuf::from(args.get(i).expect("see the top of this file"));
    match args.first().map(String::as_str) {
        Some("speed") => speed(path(1), args.get(2).map(PathBuf::from)),
        Some("room") => room(path(1), path(2), path(3), path(4), path(5)),
        _ => panic!("see the top of this file"),
    }
}

fn speed(voice: PathBuf, out: Option<PathBuf>) {
    let start = Instant::now();
    let reader = Reader::load(&voice, 2).unwrap();
    println!("loaded in {} ms", start.elapsed().as_millis());
    let hindi = "मैंने तीन होटल देखे। पहला होटल शांत है और नदी के पास है।";
    let texts = ["Done.", "Opened Kate.", "Should I send it to Asha or to Ravi?", REPLY, hindi];
    for (i, text) in texts.iter().enumerate() {
        let (language, start) = (language_of(text).unwrap(), Instant::now());
        let (mut first, mut all) = (None, Vec::new());
        for sentence in sentences(text) {
            all.extend(reader.read(&sentence, language, || true));
            first.get_or_insert(start.elapsed());
        }
        let (work, sound) =
            (start.elapsed().as_secs_f64(), all.len() as f64 / f64::from(reader.rate()));
        println!(
            "{language}: first sound after {:4} ms, {sound:4.1} s of sound, {:.2} s of work for each",
            first.unwrap().as_millis(),
            work / sound
        );
        if let Some(out) = &out {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: reader.rate() as u32,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut wav = hound::WavWriter::create(out.join(format!("{i}.wav")), spec).unwrap();
            all.iter().for_each(|s| wav.write_sample((s * 32000.0) as i16).unwrap());
            wav.finalize().unwrap();
        }
    }
}

fn room(voice: PathBuf, model: PathBuf, detector: PathBuf, stop_word: PathBuf, list: PathBuf) {
    let (to, events) = channel();
    let config = Config {
        model,
        kind: Kind::Streaming,
        detector,
        stop_word,
        language: "en".into(),
        threads: 2,
    };
    let tell = to.clone();
    let ears = Voice::start(config, Box::new(Microphone(None)), move |e| {
        tell.send(Event::Voice(e)).unwrap();
    });
    let speaker = Speaker::start(voice, move |e| drop(to.send(Event::Speaker(e))));
    let next = |wait: u64| events.recv_timeout(Duration::from_millis(wait)).ok();
    let until = |wait: u64, what: &dyn Fn(&Event) -> bool| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(wait) {
            match next(100) {
                Some(e) if what(&e) => return true,
                Some(
                    Event::Voice(VoiceEvent::Failed(e)) | Event::Speaker(SpeakerEvent::Failed(e)),
                ) => {
                    println!("FAILED: {e}");
                }
                _ => {}
            }
        }
        false
    };
    assert!(until(20_000, &|e| matches!(e, Event::Voice(VoiceEvent::Ready))), "no model");
    let start = Instant::now();
    ears.listen(Mode::HandsFree);
    let filtered =
        until(5_000, &|e| matches!(e, Event::Voice(VoiceEvent::Opened { filtered: true })));
    println!("microphone after {} ms, filtered: {filtered}", start.elapsed().as_millis());

    // Nobody speaks. It must not hear itself.
    let quick = std::env::var_os("QUICK").is_some();
    speaker.say(if quick { "I looked at the three hotels near the station." } else { REPLY });
    assert!(until(8_000, &|e| matches!(e, Event::Speaker(SpeakerEvent::Speaking(true)))), "silent");
    let (start, mut own) = (Instant::now(), Vec::new());
    loop {
        match next(100) {
            Some(Event::Speaker(SpeakerEvent::Speaking(false))) => break,
            Some(Event::Voice(VoiceEvent::Heard(h))) => own.push(h),
            _ => {}
        }
    }
    let heard = own.iter().filter(|h| **h == Heard::Started).count();
    println!(
        "alone: {:.1} s read out, heard itself {heard} times {own:?}",
        start.elapsed().as_secs_f64()
    );

    let play = std::env::var("PLAY").expect("PLAY");
    // Once in silence, to know how much of the delay is the test's own.
    let list = std::fs::read_to_string(list).unwrap();
    let both = list.lines().flat_map(|line| [(line, false), (line, true)]);
    let both = both.filter(|(_, reply)| *reply || !quick);
    for (line, reply) in both {
        let (file, said) = line.split_once('\t').unwrap();
        if reply {
            speaker.say(REPLY);
            assert!(until(8_000, &|e| matches!(e, Event::Speaker(SpeakerEvent::Speaking(true)))));
            std::thread::sleep(Duration::from_millis(1500));
        }
        while events.try_recv().is_ok() {}
        let start = Instant::now();
        let mut child =
            Command::new("sh").arg("-c").arg(format!("{play} '{file}'")).spawn().unwrap();
        let (mut quiet, mut understood) = (None, String::from("(nothing)"));
        while start.elapsed() < Duration::from_secs(8) {
            match next(100) {
                Some(Event::Voice(VoiceEvent::Heard(Heard::Started))) if quiet.is_none() => {
                    speaker.hush();
                    quiet = Some(start.elapsed().as_millis());
                }
                Some(Event::Voice(VoiceEvent::Heard(Heard::Final(text)))) => {
                    understood = text;
                    break;
                }
                _ => {}
            }
        }
        child.wait().unwrap();
        let when = if reply { "over a reply" } else { "in silence  " };
        let quiet = quiet.unwrap_or_default();
        println!("{when}: noticed after {quiet:4} ms | said: {said} | understood: {understood}");
        std::thread::sleep(Duration::from_millis(300));
    }
}
