//! Reads replies out loud. The voice runs on this computer, and falls silent at
//! once when the user begins to speak.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::SeqCst},
        mpsc::{Receiver, Sender, channel},
    },
    thread::JoinHandle,
    time::Duration,
};

use cpal::{
    BufferSize, FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use sherpa_onnx::{
    GenerationConfig, LinearResampler, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig,
    OfflineTtsSupertonicModelConfig,
};

use crate::VoiceError;

/// The files of the voice.
pub(crate) const FILES: [&str; 7] = [
    "duration_predictor.int8.onnx",
    "text_encoder.int8.onnx",
    "vector_estimator.int8.onnx",
    "vocoder.int8.onnx",
    "tts.json",
    "unicode_indexer.bin",
    "voice.bin",
];

/// The longest reply that is read out. The rest can be read on the screen.
const LONGEST: usize = 600;

fn failed(e: impl ToString) -> VoiceError {
    VoiceError::Speaker(e.to_string())
}

/// The voice model, without any sound card.
pub struct Reader(OfflineTts);

impl Reader {
    pub fn load(dir: &Path, threads: i32) -> Result<Self, VoiceError> {
        let file = |name: &str| {
            let path = dir.join(name);
            // The library ends the whole process if a file is missing.
            if path.is_file() {
                Ok(Some(path.to_string_lossy().into_owned()))
            } else {
                Err(VoiceError::Model(format!("{} is missing", path.display())))
            }
        };
        let supertonic = OfflineTtsSupertonicModelConfig {
            duration_predictor: file(FILES[0])?,
            text_encoder: file(FILES[1])?,
            vector_estimator: file(FILES[2])?,
            vocoder: file(FILES[3])?,
            tts_json: file(FILES[4])?,
            unicode_indexer: file(FILES[5])?,
            voice_style: file(FILES[6])?,
        };
        let model =
            OfflineTtsModelConfig { supertonic, num_threads: threads, ..Default::default() };
        OfflineTts::create(&OfflineTtsConfig { model, ..Default::default() })
            .map(Self)
            .ok_or_else(|| VoiceError::Model("the voice could not be loaded".into()))
    }

    pub fn rate(&self) -> i32 {
        self.0.sample_rate()
    }

    /// One sentence as sound. `wanted` is asked now and then, to end it early.
    pub fn read(
        &self,
        sentence: &str,
        language: &str,
        mut wanted: impl FnMut() -> bool + 'static,
    ) -> Vec<f32> {
        let config = GenerationConfig {
            speed: 1.1,
            extra: Some(HashMap::from([("lang".into(), language.into())])),
            ..Default::default()
        };
        self.0
            .generate_with_config(sentence, &config, Some(move |_: &[f32], _| wanted()))
            .map(|sound| sound.samples().to_vec())
            .unwrap_or_default()
    }
}

/// `None` if this voice cannot read the text.
pub fn language_of(text: &str) -> Option<&'static str> {
    let count = |from: char, to: char| text.chars().filter(|c| (from..=to).contains(c)).count();
    if count('\u{0980}', '\u{09ff}') > 0 {
        None
    } else if count('\u{0900}', '\u{097f}') > 0 {
        Some("hi")
    } else {
        Some("en")
    }
}

/// What is said: no addresses, no signs, one sentence after the other.
pub fn sentences(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut length = 0;
    for word in text.split_whitespace() {
        let word: String = if word.contains("://") {
            "link".into()
        } else {
            word.chars().filter(|c| !"*_`#|<>{}[]\"“”\0".contains(*c)).collect()
        };
        length += word.chars().count() + 1;
        if length > LONGEST {
            break;
        }
        if word.chars().any(char::is_alphanumeric) {
            words.push(word);
        }
    }
    let mut all = vec![String::new()];
    for word in words {
        let ends = word.ends_with(['.', '!', '?', '।', ':', ';']);
        if let Some(sentence) = all.last_mut() {
            if !sentence.is_empty() {
                sentence.push(' ');
            }
            sentence.push_str(&word);
            // Short pieces such as "1." belong to what follows.
            if ends && sentence.chars().count() > 12 {
                all.push(String::new());
            }
        }
    }
    all.retain(|s| !s.is_empty());
    all
}

/// Whether these words are a piece of the reply. If they were heard while it was
/// read out, nobody can say if the user or the loudspeaker said them.
pub fn is_part_of(words: &str, reply: &str) -> bool {
    let plain = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (words, reply) = (plain(words), plain(reply));
    !words.is_empty() && reply.windows(words.len()).any(|part| part == words)
}

/// Sound that waits to be played.
#[derive(Default)]
struct Queue {
    sound: Mutex<VecDeque<f32>>,
    /// Goes up when what is being said does not count any more.
    turn: AtomicU64,
}

impl Queue {
    fn sound(&self) -> MutexGuard<'_, VecDeque<f32>> {
        self.sound.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends in a few milliseconds of fading, because a hard cut clicks.
    fn hush(&self) -> u64 {
        const FADE: usize = 240;
        let turn = self.turn.fetch_add(1, SeqCst) + 1;
        let mut sound = self.sound();
        sound.truncate(FADE);
        let n = sound.len() as f32;
        for (i, s) in sound.iter_mut().enumerate() {
            *s *= 1.0 - i as f32 / n;
        }
        turn
    }

    /// Adds sound, unless it is outdated.
    fn add(&self, turn: u64, samples: &[f32]) -> bool {
        let mut sound = self.sound();
        let counts = self.turn.load(SeqCst) == turn;
        if counts {
            sound.extend(samples);
        }
        counts
    }
}

struct Say {
    turn: u64,
    text: String,
}

/// Speaks through the system's loudspeaker. The model stays in memory.
pub struct Speaker {
    queue: Arc<Queue>,
    to: Option<Sender<Say>>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeakerEvent {
    /// It really makes a sound, or has ended.
    Speaking(bool),
    Failed(String),
}

impl Speaker {
    pub fn start(dir: PathBuf, on: impl Fn(SpeakerEvent) + Send + 'static) -> Self {
        let (to, from) = channel();
        let queue = Arc::new(Queue::default());
        let shared = queue.clone();
        let thread = std::thread::Builder::new()
            .name("speaker".into())
            .spawn(move || run(&dir, &from, &shared, &on))
            .map_err(|e| tracing::error!("no thread for the replies: {e}"))
            .ok();
        Self { queue, to: Some(to), thread }
    }

    /// Says this instead of anything else.
    pub fn say(&self, text: &str) {
        let turn = self.queue.hush();
        if let Some(to) = &self.to {
            let _ = to.send(Say { turn, text: text.into() });
        }
    }

    /// Falls silent. When this returns, nothing new is played.
    pub fn hush(&self) {
        self.queue.hush();
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.queue.hush();
        drop(self.to.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(dir: &Path, from: &Receiver<Say>, queue: &Arc<Queue>, on: &dyn Fn(SpeakerEvent)) {
    // Before the first reply, so that it does not have to wait.
    let mut reader = Reader::load(dir, 2).map_err(|e| tracing::warn!("replies: {e}")).ok();
    while let Ok(Say { turn, text }) = from.recv() {
        let mut speaking = false;
        let result = speak(dir, &mut reader, queue, turn, &text, &mut || {
            speaking = true;
            on(SpeakerEvent::Speaking(true));
        });
        if speaking {
            on(SpeakerEvent::Speaking(false));
        }
        if let Err(e) = result {
            on(SpeakerEvent::Failed(e.to_string()));
        }
    }
}

/// Seconds of sound that are left when the next sentence is read. That takes
/// less than one.
const AHEAD: f32 = 2.0;

fn speak(
    dir: &Path,
    reader: &mut Option<Reader>,
    queue: &Arc<Queue>,
    turn: u64,
    text: &str,
    started: &mut dyn FnMut(),
) -> Result<(), VoiceError> {
    let current = || queue.turn.load(SeqCst) == turn;
    let Some(language) = language_of(text) else { return Ok(()) };
    if !current() {
        return Ok(());
    }
    let reader = match reader {
        Some(reader) => reader,
        // Two threads, like the recogniser. They hardly ever run together.
        None => reader.insert(Reader::load(dir, 2)?),
    };
    let mut output = None;
    for sentence in sentences(text) {
        // Reading far ahead would keep the processor busy just when the user
        // begins to speak, and be for nothing after an interruption.
        while let Some((_, rate)) = &output
            && current()
            && queue.sound().len() as f32 > AHEAD * *rate as f32
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let shared = queue.clone();
        let sound = reader.read(&sentence, language, move || shared.turn.load(SeqCst) == turn);
        if !current() {
            return Ok(());
        }
        let (_, rate) = match &output {
            Some(output) => output,
            None => {
                let new = play(queue.clone())?;
                started();
                output.insert(new)
            }
        };
        let sound = resample(sound, reader.rate(), *rate)?;
        if !queue.add(turn, &sound) {
            break;
        }
    }
    // Also after `hush`, so that the short fade is heard.
    while output.is_some() && !queue.sound().is_empty() {
        std::thread::sleep(Duration::from_millis(10));
    }
    // What the sound card still holds.
    if current() {
        std::thread::sleep(Duration::from_millis(80));
    }
    Ok(())
}

fn resample(sound: Vec<f32>, from: i32, to: i32) -> Result<Vec<f32>, VoiceError> {
    if from == to {
        return Ok(sound);
    }
    LinearResampler::create(from, to)
        .map(|r| r.resample(&sound, true))
        .ok_or_else(|| failed(format!("{to} samples per second are not supported")))
}

fn play(queue: Arc<Queue>) -> Result<(cpal::Stream, i32), VoiceError> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| failed("this computer has none"))?;
    let config = device.default_output_config().map_err(failed)?;
    let rate = config.sample_rate() as i32;
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, &queue),
        SampleFormat::I16 => build::<i16>(&device, &config, &queue),
        SampleFormat::I32 => build::<i32>(&device, &config, &queue),
        other => Err(failed(format!("the sound format {other} is not supported"))),
    }?;
    stream.play().map_err(failed)?;
    Ok((stream, rate))
}

fn build<T: SizedSample + FromSample<f32> + Send + 'static>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    queue: &Arc<Queue>,
) -> Result<cpal::Stream, VoiceError> {
    let channels = usize::from(config.channels());
    let with = |size| {
        let queue = queue.clone();
        let mut config: cpal::StreamConfig = config.config();
        config.buffer_size = size;
        device.build_output_stream(
            config,
            move |out: &mut [T], _: &_| {
                let mut sound = queue.sound();
                for frame in out.chunks_mut(channels) {
                    frame.fill(T::from_sample(sound.pop_front().unwrap_or(0.0)));
                }
            },
            |e| tracing::debug!("loudspeaker: {e}"),
            None,
        )
    };
    // A small buffer, so that it falls silent quickly.
    with(BufferSize::Fixed(1024)).or_else(|_| with(BufferSize::Default)).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_can_be_said_is_said() {
        let text =
            "**Done.** I sent it to `Asha`.  See https://example.test/a?b=1 for more! 1. End";
        assert_eq!(sentences(text), ["Done. I sent it to Asha.", "See link for more!", "1. End"]);
        assert!(sentences(" \n -- ").is_empty());
        let long = sentences(&"word ".repeat(1000)).join(" ");
        assert!(long.len() <= LONGEST, "{}", long.len());
    }

    #[test]
    fn the_script_decides_the_language() {
        assert_eq!(language_of("Opened Kate"), Some("en"));
        assert_eq!(language_of("Kate खुल गया"), Some("hi"));
        assert_eq!(language_of("কেট খোলা হয়েছে"), None, "this voice has no Bengali");
    }

    #[test]
    fn its_own_words_are_recognised() {
        let reply = "I looked at three hotels. The first one is quiet.";
        assert!(is_part_of("The first one", reply) && is_part_of("hotels, the", reply));
        assert!(!is_part_of("Book the first one", reply));
        assert!(!is_part_of("first hotels", reply) && !is_part_of("", reply));
    }

    #[test]
    fn hush_ends_the_sound_and_refuses_what_comes_too_late() {
        let queue = Queue::default();
        let turn = queue.hush();
        assert!(queue.add(turn, &[1.0; 9000]));
        queue.hush();
        assert!(!queue.add(turn, &[1.0; 9000]), "it was made for an outdated reply");
        let sound = queue.sound();
        assert!(sound.len() < 500 && sound[0] > 0.99 && sound[sound.len() - 1] < 0.01);
    }
}
