//! The speech models. Everything runs on this computer's processor.

use std::{path::Path, sync::Arc};

use sherpa_onnx::{
    KeywordSpotter, KeywordSpotterConfig, OfflineOmnilingualAsrCtcModelConfig, OfflineRecognizer,
    OfflineRecognizerConfig, OnlineRecognizer, OnlineRecognizerConfig, OnlineStream,
    SileroVadModelConfig, VadModelConfig, VoiceActivityDetector,
};

use crate::{FRAME, RATE, VoiceError};

/// Turns speech into text, one utterance at a time.
pub trait Transcriber {
    fn push(&mut self, samples: &[f32]);
    /// The words so far, if they can be had without extra work.
    fn partial(&mut self) -> Option<String>;
    /// The words so far, as good as they can be now. More may still come.
    fn text(&mut self) -> String;
    /// The final words. Afterwards it is ready for the next utterance.
    fn finish(&mut self) -> String;
    /// Someone said "stop" since the last call.
    fn stop_word(&mut self) -> bool {
        false
    }
}

pub trait SpeechDetector {
    /// One frame of [`FRAME`] samples.
    fn is_speech(&mut self, frame: &[f32]) -> bool;
    fn reset(&mut self);
}

/// What kind of model a folder holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Gives words while the user is speaking.
    Streaming,
    /// The same, for a smaller model with one output.
    StreamingCtc,
    /// Needs the whole utterance.
    Whole,
}

/// A loaded model. Loading takes seconds, so it is kept and shared.
#[derive(Clone)]
pub struct Engine(Inner);

#[derive(Clone)]
enum Inner {
    Streaming(Arc<OnlineRecognizer>),
    Whole(Arc<OfflineRecognizer>),
}

impl Engine {
    pub fn load(dir: &Path, kind: Kind, threads: i32) -> Result<Self, VoiceError> {
        let file = |name: &str| {
            let path = dir.join(name);
            // The library ends the whole process if a file is missing.
            if path.is_file() {
                Ok(Some(path.to_string_lossy().into_owned()))
            } else {
                Err(VoiceError::Model(format!("{} is missing", path.display())))
            }
        };
        let failed = || VoiceError::Model(format!("{} could not be loaded", dir.display()));
        if kind == Kind::Whole {
            let mut config = OfflineRecognizerConfig::default();
            config.model_config.omnilingual =
                OfflineOmnilingualAsrCtcModelConfig { model: file("model.int8.onnx")? };
            config.model_config.tokens = file("tokens.txt")?;
            config.model_config.num_threads = threads;
            let model = OfflineRecognizer::create(&config).ok_or_else(failed)?;
            return Ok(Self(Inner::Whole(Arc::new(model))));
        }
        let mut config = OnlineRecognizerConfig::default();
        let model = &mut config.model_config;
        if kind == Kind::StreamingCtc {
            model.nemo_ctc.model = file("model.int8.onnx")?;
        } else {
            model.transducer.encoder = file("encoder.int8.onnx")?;
            model.transducer.decoder = file("decoder.int8.onnx")?;
            model.transducer.joiner = file("joiner.int8.onnx")?;
        }
        model.tokens = file("tokens.txt")?;
        model.num_threads = threads;
        config.decoding_method = Some("greedy_search".into());
        // The listener decides when an utterance ends.
        config.enable_endpoint = false;
        let model = OnlineRecognizer::create(&config).ok_or_else(failed)?;
        Ok(Self(Inner::Streaming(Arc::new(model))))
    }

    /// `language` is `en`, `hi`, or `auto`. Models with one language ignore it.
    pub fn transcriber(&self, language: &str) -> Box<dyn Transcriber> {
        match &self.0 {
            Inner::Streaming(model) => Box::new(Streaming::new(model.clone(), language.to_owned())),
            Inner::Whole(model) => {
                Box::new(Whole { model: model.clone(), samples: Vec::new(), done: None })
            }
        }
    }
}

struct Streaming {
    model: Arc<OnlineRecognizer>,
    language: String,
    stream: OnlineStream,
}

impl Streaming {
    fn new(model: Arc<OnlineRecognizer>, language: String) -> Self {
        let stream = Self::stream(&model, &language);
        Self { model, language, stream }
    }

    fn stream(model: &OnlineRecognizer, language: &str) -> OnlineStream {
        let stream = model.create_stream();
        stream.set_option("language", language);
        stream
    }

    fn decode(&self) {
        while self.model.is_ready(&self.stream) {
            self.model.decode(&self.stream);
        }
    }

    fn words(&self) -> String {
        self.model.get_result(&self.stream).map(|r| r.text.trim().to_owned()).unwrap_or_default()
    }
}

impl Transcriber for Streaming {
    fn push(&mut self, samples: &[f32]) {
        self.stream.accept_waveform(RATE as i32, samples);
        self.decode();
    }

    fn partial(&mut self) -> Option<String> {
        Some(self.words())
    }

    fn text(&mut self) -> String {
        self.words()
    }

    fn finish(&mut self) -> String {
        // The model looks a little ahead. With less than this, the last word
        // loses its end. More only takes longer. See docs/VOICE.md.
        self.stream.accept_waveform(RATE as i32, &[0.0; RATE as usize * 32 / 100]);
        self.stream.input_finished();
        self.decode();
        let words = self.words();
        self.stream = Self::stream(&self.model, &self.language);
        words
    }
}

struct Whole {
    model: Arc<OfflineRecognizer>,
    samples: Vec<f32>,
    /// The words, and how much sound they were made from.
    done: Option<(usize, String)>,
}

/// Less than this is not worth reading again.
const NEW_SOUND: usize = RATE as usize * 45 / 100;

impl Transcriber for Whole {
    fn push(&mut self, samples: &[f32]) {
        self.samples.extend_from_slice(samples);
    }

    fn partial(&mut self) -> Option<String> {
        None
    }

    fn text(&mut self) -> String {
        if let Some((len, words)) = &self.done
            && self.samples.len() - len < NEW_SOUND
        {
            return words.clone();
        }
        let stream = self.model.create_stream();
        stream.accept_waveform(RATE as i32, &self.samples);
        self.model.decode(&stream);
        let words = stream.get_result().map(|r| r.text.trim().to_owned()).unwrap_or_default();
        self.done = Some((self.samples.len(), words.clone()));
        words
    }

    fn finish(&mut self) -> String {
        let words = if self.samples.is_empty() { String::new() } else { self.text() };
        self.samples.clear();
        self.done = None;
        words
    }
}

/// Silero VAD: tells speech from noise.
pub struct Detector(VoiceActivityDetector);

impl Detector {
    pub fn load(model: &Path) -> Result<Self, VoiceError> {
        if !model.is_file() {
            return Err(VoiceError::Model(format!("{} is missing", model.display())));
        }
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(model.to_string_lossy().into_owned()),
                threshold: 0.5,
                // The listener measures the silence itself.
                min_silence_duration: 0.06,
                min_speech_duration: 0.09,
                window_size: FRAME as i32,
                ..Default::default()
            },
            sample_rate: RATE as i32,
            num_threads: 1,
            ..Default::default()
        };
        // It keeps the sound of one utterance, which this app never reads.
        VoiceActivityDetector::create(&config, 65.0)
            .map(Self)
            .ok_or_else(|| VoiceError::Model("the speech detector could not be loaded".into()))
    }
}

impl SpeechDetector for Detector {
    fn is_speech(&mut self, frame: &[f32]) -> bool {
        self.0.accept_waveform(frame);
        // It also collects segments. They are not needed here.
        while !self.0.is_empty() {
            self.0.pop();
        }
        self.0.detected()
    }

    fn reset(&mut self) {
        self.0.reset();
    }
}

/// Listens for "stop" and nothing else. The big model often misses a single
/// short word, and stopping must not depend on that.
#[derive(Clone)]
pub struct StopWord(Arc<KeywordSpotter>);

/// "Stop" in the pieces of words that the model knows, as people really say it.
const STOP: &str = "▁ST O P @stop\n▁S T O P @stop\n▁ST O PP @stop\n▁ST U P @stop\n";

impl StopWord {
    /// How sure it has to be, from 0 to 1. Measured in docs/VOICE.md: a higher
    /// value misses more, a lower one does not find more.
    pub const THRESHOLD: f32 = 0.1;

    pub fn load(dir: &Path, threshold: f32) -> Result<Self, VoiceError> {
        let file = |name: &str| {
            let path = dir.join(name);
            if path.is_file() {
                Ok(Some(path.to_string_lossy().into_owned()))
            } else {
                Err(VoiceError::Model(format!("{} is missing", path.display())))
            }
        };
        let mut config = KeywordSpotterConfig::default();
        let model = &mut config.model_config;
        model.transducer.encoder = file(Self::FILES[0])?;
        model.transducer.decoder = file(Self::FILES[1])?;
        model.transducer.joiner = file(Self::FILES[2])?;
        model.tokens = file(Self::FILES[3])?;
        model.num_threads = 1;
        config.keywords_score = 1.5;
        config.keywords_threshold = threshold;
        config.keywords_buf = Some(STOP.into());
        KeywordSpotter::create(&config)
            .map(|k| Self(Arc::new(k)))
            .ok_or_else(|| VoiceError::Model("the stop word could not be loaded".into()))
    }

    pub const FILES: [&str; 4] = [
        "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
        "decoder-epoch-12-avg-2-chunk-16-left-64.onnx",
        "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
        "tokens.txt",
    ];

    pub fn start(&self) -> StopEar {
        StopEar { model: self.0.clone(), stream: self.0.create_stream() }
    }

    /// Adds the stop word to another model. Both hear the same sound.
    pub fn with(&self, words: Box<dyn Transcriber>) -> Box<dyn Transcriber> {
        Box::new(WithStop { words, stop: self.clone(), ear: self.start(), heard: false })
    }
}

struct WithStop {
    words: Box<dyn Transcriber>,
    stop: StopWord,
    ear: StopEar,
    heard: bool,
}

impl Transcriber for WithStop {
    fn push(&mut self, samples: &[f32]) {
        // First the quick one. The other may be busy for a while.
        self.heard |= self.ear.hears_stop(samples);
        self.words.push(samples);
    }

    fn partial(&mut self) -> Option<String> {
        self.words.partial()
    }

    fn text(&mut self) -> String {
        self.words.text()
    }

    fn finish(&mut self) -> String {
        // It needs a little silence after the word, too.
        self.heard |= self.ear.hears_stop(&[0.0; RATE as usize * 4 / 10]);
        self.ear = self.stop.start();
        self.words.finish()
    }

    fn stop_word(&mut self) -> bool {
        std::mem::take(&mut self.heard)
    }
}

pub struct StopEar {
    model: Arc<KeywordSpotter>,
    stream: OnlineStream,
}

impl StopEar {
    /// True once for every "stop" in the sound.
    pub fn hears_stop(&mut self, samples: &[f32]) -> bool {
        self.stream.accept_waveform(RATE as i32, samples);
        let mut heard = false;
        while self.model.is_ready(&self.stream) {
            self.model.decode(&self.stream);
            if self.model.get_result(&self.stream).is_some_and(|r| !r.keyword.is_empty()) {
                heard = true;
                self.model.reset(&self.stream);
            }
        }
        heard
    }
}
