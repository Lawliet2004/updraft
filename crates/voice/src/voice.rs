//! The thread that listens. It owns the models and opens the microphone only
//! while the user wants to be heard.

use std::{
    any::Any,
    path::PathBuf,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use crate::{
    FRAME, RATE, VoiceError,
    engine::{Detector, Engine, Kind, SpeechDetector, StopWord, Transcriber},
    listen::{Heard, Listener, Mode},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceEvent {
    /// The models are loaded.
    Ready,
    /// The microphone was really opened. `filtered`: it does not hear what this
    /// computer plays.
    Opened {
        filtered: bool,
    },
    Closed,
    /// It is open, but nothing at all comes from it. It may be muted.
    Silent,
    Heard(Heard),
    Failed(String),
}

/// Something that sound comes from.
pub trait Source: Send {
    /// Sound arrives until the result is dropped. `filter` asks for a microphone
    /// that does not hear this computer itself. Not every system has one.
    fn open(&self, filter: bool, to: Sound) -> Result<Listening, VoiceError>;
}

/// Keeps a source open.
pub struct Listening {
    filtered: bool,
    #[expect(dead_code, reason = "closes the source when dropped")]
    guard: Box<dyn Any>,
}

impl Listening {
    pub fn new(filtered: bool, guard: impl Any) -> Self {
        Self { filtered, guard: Box::new(guard) }
    }
}

/// Where a source sends its sound: one channel, [`RATE`] samples per second.
#[derive(Clone)]
pub struct Sound {
    to: Sender<Message>,
    session: u64,
}

impl Sound {
    pub fn send(&self, samples: Vec<f32>) {
        // Fails only when the voice thread has ended.
        let _ = self.to.send(Message::Sound(self.session, samples));
    }

    pub fn failed(&self, e: VoiceError) {
        let _ = self.to.send(Message::Broken(self.session, e));
    }
}

enum Message {
    Listen(Mode),
    Finish,
    Close,
    Sound(u64, Vec<f32>),
    Broken(u64, VoiceError),
    Quit,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub model: PathBuf,
    pub kind: Kind,
    pub detector: PathBuf,
    pub stop_word: PathBuf,
    pub language: String,
    pub threads: i32,
}

type Parts = (
    Box<dyn FnMut() -> Box<dyn Transcriber>>,
    Box<dyn FnMut() -> Result<Box<dyn SpeechDetector>, VoiceError>>,
);

pub struct Voice {
    to: Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

impl Voice {
    /// Returns at once. The models are loaded on the new thread.
    pub fn start(
        config: Config,
        source: Box<dyn Source>,
        on: impl Fn(VoiceEvent) + Send + 'static,
    ) -> Self {
        Self::with(
            move || {
                let engine = Engine::load(&config.model, config.kind, config.threads)?;
                let stop = StopWord::load(&config.stop_word, StopWord::THRESHOLD)?;
                // Fails now rather than at the first word.
                Detector::load(&config.detector)?;
                Ok((
                    Box::new(move || stop.with(engine.transcriber(&config.language))),
                    Box::new(move || Ok(Box::new(Detector::load(&config.detector)?) as _)),
                ))
            },
            source,
            on,
        )
    }

    fn with(
        load: impl FnOnce() -> Result<Parts, VoiceError> + Send + 'static,
        source: Box<dyn Source>,
        on: impl Fn(VoiceEvent) + Send + 'static,
    ) -> Self {
        let (to, from) = channel();
        let own = to.clone();
        let thread = std::thread::Builder::new()
            .name("voice".into())
            .spawn(move || match load() {
                Ok(parts) => {
                    on(VoiceEvent::Ready);
                    run(&own, &from, parts, &*source, &on);
                }
                Err(e) => on(VoiceEvent::Failed(e.to_string())),
            })
            .map_err(|e| tracing::error!("no voice thread: {e}"))
            .ok();
        Self { to, thread }
    }

    /// Opens the microphone. Does nothing if it is open already.
    pub fn listen(&self, mode: Mode) {
        let _ = self.to.send(Message::Listen(mode));
    }

    /// The user is done speaking. What was said still counts.
    pub fn finish(&self) {
        let _ = self.to.send(Message::Finish);
    }

    /// Closes the microphone and forgets what was said.
    pub fn close(&self) {
        let _ = self.to.send(Message::Close);
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        let _ = self.to.send(Message::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Session {
    id: u64,
    mode: Mode,
    listener: Listener<Box<dyn Transcriber>, Box<dyn SpeechDetector>>,
    /// Less than one frame.
    rest: Vec<f32>,
    /// The key was released. This much more sound is still taken, because people
    /// let go while they say the last word.
    left: Option<usize>,
    /// Samples without anything, one after another.
    nothing: usize,
    _open: Listening,
}

const TAIL: usize = RATE as usize * 150 / 1000;

/// An open microphone sends sound all the time, also in a silent room. The bar
/// must not say that it listens when nothing arrives any more.
const DEAD: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 3 });
/// Every real microphone has more noise than this, also in a silent room.
const NOTHING: f32 = 3e-5;
/// Samples without anything, before the user is asked about it.
const MUTED: usize = 3 * RATE as usize;
const DEAD_TEXT: &str = "The microphone stopped sending sound. Is it still connected?";

fn run(
    own: &Sender<Message>,
    from: &Receiver<Message>,
    (mut transcriber, mut detector): Parts,
    source: &dyn Source,
    on: &dyn Fn(VoiceEvent),
) {
    let mut session: Option<Session> = None;
    let mut next = 0;
    let mut heard = Vec::new();
    let mut last = Instant::now();
    loop {
        let message = if session.is_some() {
            match from.recv_timeout(DEAD.saturating_sub(last.elapsed())) {
                Err(RecvTimeoutError::Timeout) => {
                    // It was pulled out, or the sound server has ended.
                    session = None;
                    on(VoiceEvent::Closed);
                    on(VoiceEvent::Failed(DEAD_TEXT.into()));
                    continue;
                }
                other => other.ok(),
            }
        } else {
            from.recv().ok()
        };
        let Some(message) = message else { break };
        match message {
            Message::Quit => break,
            Message::Listen(mode) => {
                if session.as_ref().is_some_and(|s| s.mode == mode && s.left.is_none()) {
                    continue;
                }
                next += 1;
                let sound = Sound { to: own.clone(), session: next };
                // It stays open while replies are read out, or a video plays.
                let filter = mode == Mode::HandsFree;
                let opened = detector().and_then(|d| Ok((d, source.open(filter, sound)?)));
                let was_open = session.take().is_some();
                match opened {
                    Ok((detector, open)) => {
                        let filtered = open.filtered;
                        last = Instant::now();
                        session = Some(Session {
                            id: next,
                            mode,
                            listener: Listener::new(mode, transcriber(), detector),
                            rest: Vec::new(),
                            left: None,
                            nothing: 0,
                            _open: open,
                        });
                        on(VoiceEvent::Opened { filtered });
                    }
                    Err(e) => {
                        if was_open {
                            on(VoiceEvent::Closed);
                        }
                        on(VoiceEvent::Failed(e.to_string()));
                    }
                }
            }
            Message::Finish => {
                if let Some(s) = &mut session {
                    s.left.get_or_insert(TAIL);
                }
            }
            Message::Close => {
                if session.take().is_some() {
                    on(VoiceEvent::Closed);
                }
            }
            Message::Broken(id, e) => {
                if session.take_if(|s| s.id == id).is_some() {
                    on(VoiceEvent::Closed);
                    on(VoiceEvent::Failed(e.to_string()));
                }
            }
            Message::Sound(id, samples) => {
                let Some(s) = session.as_mut().filter(|s| s.id == id) else { continue };
                last = Instant::now();
                if samples.iter().any(|s| s.abs() > NOTHING) {
                    s.nothing = 0;
                } else if s.nothing < MUTED {
                    s.nothing += samples.len();
                    if s.nothing >= MUTED {
                        on(VoiceEvent::Silent);
                    }
                }
                s.rest.extend_from_slice(&samples);
                let whole = s.rest.len() / FRAME * FRAME;
                for frame in s.rest[..whole].as_chunks::<FRAME>().0 {
                    s.listener.frame(frame, &mut heard);
                }
                s.rest.drain(..whole);
                let mut over = false;
                if let Some(left) = &mut s.left {
                    *left = left.saturating_sub(samples.len());
                    if *left == 0 {
                        s.listener.finish(&mut heard);
                        over = true;
                    }
                }
                let ended = |h: &Heard| matches!(h, Heard::Final(_) | Heard::Nothing);
                over |= s.mode == Mode::Once && heard.iter().any(ended);
                if over {
                    // First closed, then acted on.
                    session = None;
                    on(VoiceEvent::Closed);
                }
                for h in heard.drain(..) {
                    on(VoiceEvent::Heard(h));
                }
            }
        }
    }
    if session.take().is_some() {
        on(VoiceEvent::Closed);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    struct Count(usize);
    impl Transcriber for Count {
        fn push(&mut self, samples: &[f32]) {
            self.0 += samples.iter().filter(|s| **s > 0.0).count();
        }
        fn partial(&mut self) -> Option<String> {
            None
        }
        fn text(&mut self) -> String {
            if self.0 == 0 { String::new() } else { format!("{}", self.0) }
        }
        fn finish(&mut self) -> String {
            let text = self.text();
            self.0 = 0;
            text
        }
    }
    struct Loud;
    impl SpeechDetector for Loud {
        fn is_speech(&mut self, frame: &[f32]) -> bool {
            frame[0] > 0.0
        }
        fn reset(&mut self) {}
    }

    /// Hands out the sender, and notes when it is closed.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Vec<Sound>>>, Arc<()>);
    impl Source for Fake {
        fn open(&self, _: bool, to: Sound) -> Result<Listening, VoiceError> {
            self.0.lock().unwrap().push(to);
            Ok(Listening::new(false, self.1.clone()))
        }
    }

    fn start() -> (Voice, Fake, Receiver<VoiceEvent>) {
        let (tx, rx) = channel();
        let fake = Fake::default();
        let voice = Voice::with(
            || Ok((Box::new(|| Box::new(Count(0))), Box::new(|| Ok(Box::new(Loud) as _)))),
            Box::new(fake.clone()),
            move |e| drop(tx.send(e)),
        );
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Ready);
        (voice, fake, rx)
    }
    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn push_to_talk_takes_the_end_of_the_last_word_and_closes_the_microphone() {
        let (voice, fake, rx) = start();
        voice.listen(Mode::Hold);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Opened { filtered: false });
        let sound = fake.0.lock().unwrap()[0].clone();
        sound.send(vec![1.0; 1000]);
        voice.finish();
        sound.send(vec![1.0; 1000]);
        sound.send(vec![1.0; 2000]);
        // Too late, the microphone is closed by now.
        sound.send(vec![1.0; 2000]);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Closed);
        let VoiceEvent::Heard(Heard::Final(n)) = rx.recv_timeout(WAIT).unwrap() else { panic!() };
        assert!((3500..=4000).contains(&n.parse::<usize>().unwrap()), "{n}");
        assert_eq!(Arc::strong_count(&fake.1), 2, "the source must be closed");
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn closing_forgets_what_was_said() {
        let (voice, fake, rx) = start();
        voice.listen(Mode::HandsFree);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Opened { filtered: false });
        fake.0.lock().unwrap()[0].send(vec![1.0; 8000]);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Heard(Heard::Started));
        voice.close();
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Closed);
        fake.0.lock().unwrap()[0].send(vec![0.0; 16000]);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn a_microphone_that_breaks_is_reported() {
        let (voice, fake, rx) = start();
        voice.listen(Mode::Once);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Opened { filtered: false });
        fake.0.lock().unwrap()[0].failed(VoiceError::Microphone("unplugged".into()));
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Closed);
        assert_eq!(
            rx.recv_timeout(WAIT).unwrap(),
            VoiceEvent::Failed("Microphone: unplugged".into())
        );
    }

    #[test]
    fn a_muted_microphone_is_noticed_once() {
        let (voice, fake, rx) = start();
        voice.listen(Mode::HandsFree);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Opened { filtered: false });
        let sound = fake.0.lock().unwrap()[0].clone();
        sound.send(vec![0.0; 40_000]);
        // The noise of a room, which is no speech.
        sound.send(vec![-0.0005; 3200]);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        sound.send(vec![0.0; 48_000]);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Silent);
        sound.send(vec![0.0; 96_000]);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn a_microphone_that_falls_silent_for_good_is_not_shown_as_open() {
        let (voice, fake, rx) = start();
        voice.listen(Mode::HandsFree);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Opened { filtered: false });
        // A quiet room still sends sound.
        for _ in 0..6 {
            fake.0.lock().unwrap()[0].send(vec![0.0; 3200]);
            assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        }
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Closed);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Failed(DEAD_TEXT.into()));
        voice.listen(Mode::Hold);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Opened { filtered: false });
    }

    #[test]
    fn missing_models_are_reported_and_nothing_hangs() {
        let (tx, rx) = channel();
        let voice = Voice::start(
            Config {
                model: "/nowhere".into(),
                kind: Kind::Streaming,
                detector: "/nowhere".into(),
                stop_word: "/nowhere".into(),
                language: "en".into(),
                threads: 1,
            },
            Box::new(Fake::default()),
            move |e| drop(tx.send(e)),
        );
        assert!(matches!(rx.recv_timeout(WAIT).unwrap(), VoiceEvent::Failed(_)));
        voice.listen(Mode::Hold);
        voice.finish();
    }
}
