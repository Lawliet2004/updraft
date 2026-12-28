//! Decides when the user started and stopped speaking. No threads, no clock and
//! no microphone: it is given one frame of sound after the other.

use std::collections::VecDeque;

use crate::{
    FRAME, RATE,
    engine::{SpeechDetector, Transcriber},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The user holds a key. Only letting go ends the utterance.
    Hold,
    /// One utterance, ended by silence.
    Once,
    /// One utterance after the other.
    HandsFree,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// Someone began to speak.
    Started,
    /// The word "stop". Acting on it cannot wait for the rest.
    Stop,
    /// The words so far. They may still change.
    Partial(String),
    /// A short silence. These are probably the final words, but nothing may
    /// act on them yet: the user may only have taken a breath.
    Settled(String),
    /// The utterance is over.
    Final(String),
    /// It is over, and there were no words in it.
    Nothing,
}

const fn frames(ms: usize) -> usize {
    (ms * RATE as usize / 1000).div_ceil(FRAME)
}

/// Shown as settled after this much silence.
const SETTLED: usize = frames(350);
/// Over after this much. Long enough for "Click A... no wait, click B".
const OVER: usize = frames(700);
/// Kept from before the detector noticed the first word.
const BEFORE: usize = frames(640);
const GIVE_UP: usize = frames(8_000);
const LONGEST: usize = frames(60_000);

pub struct Listener<T, D> {
    mode: Mode,
    words: T,
    detector: D,
    before: VecDeque<Vec<f32>>,
    speaking: bool,
    /// Frames since the last speech, or since the start.
    silence: usize,
    length: usize,
    shown: String,
}

impl<T: Transcriber, D: SpeechDetector> Listener<T, D> {
    pub fn new(mode: Mode, words: T, detector: D) -> Self {
        Self {
            mode,
            words,
            detector,
            before: VecDeque::with_capacity(BEFORE),
            speaking: mode == Mode::Hold,
            silence: 0,
            length: 0,
            shown: String::new(),
        }
    }

    /// Takes one frame of [`FRAME`] samples at [`RATE`].
    pub fn frame(&mut self, frame: &[f32], out: &mut Vec<Heard>) {
        if self.mode == Mode::Hold {
            self.push(frame, out);
            return;
        }
        let speech = self.detector.is_speech(frame);
        if !self.speaking {
            if self.before.len() == BEFORE {
                self.before.pop_front();
            }
            self.before.push_back(frame.to_vec());
            self.silence += 1;
            if speech {
                self.speaking = true;
                self.silence = 0;
                self.length = 0;
                out.push(Heard::Started);
                for frame in std::mem::take(&mut self.before) {
                    self.words.push(&frame);
                }
            } else if self.mode == Mode::Once && self.silence >= GIVE_UP {
                self.silence = 0;
                out.push(Heard::Nothing);
            }
            return;
        }
        self.push(frame, out);
        self.length += 1;
        self.silence = if speech { 0 } else { self.silence + 1 };
        if self.silence == SETTLED {
            let text = self.words.text();
            if !text.is_empty() {
                self.shown.clone_from(&text);
                out.push(Heard::Settled(text));
            }
        }
        if self.silence >= OVER || self.length >= LONGEST {
            self.finish(out);
        }
    }

    /// The user let go of the key, or ended it in another way.
    pub fn finish(&mut self, out: &mut Vec<Heard>) {
        let text = self.words.finish();
        if self.words.stop_word() {
            out.push(Heard::Stop);
        }
        self.shown.clear();
        self.before.clear();
        self.detector.reset();
        self.speaking = self.mode == Mode::Hold;
        self.silence = 0;
        out.push(if text.is_empty() { Heard::Nothing } else { Heard::Final(text) });
    }

    fn push(&mut self, frame: &[f32], out: &mut Vec<Heard>) {
        self.words.push(frame);
        if self.words.stop_word() {
            out.push(Heard::Stop);
        }
        if let Some(text) = self.words.partial()
            && !text.is_empty()
            && text != self.shown
        {
            self.shown.clone_from(&text);
            out.push(Heard::Partial(text));
        }
    }
}

impl<T: Transcriber + ?Sized> Transcriber for Box<T> {
    fn push(&mut self, samples: &[f32]) {
        (**self).push(samples);
    }
    fn partial(&mut self) -> Option<String> {
        (**self).partial()
    }
    fn text(&mut self) -> String {
        (**self).text()
    }
    fn finish(&mut self) -> String {
        (**self).finish()
    }
    fn stop_word(&mut self) -> bool {
        (**self).stop_word()
    }
}

impl<D: SpeechDetector + ?Sized> SpeechDetector for Box<D> {
    fn is_speech(&mut self, frame: &[f32]) -> bool {
        (**self).is_speech(frame)
    }
    fn reset(&mut self) {
        (**self).reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every frame carries one number: which word is being said, or 0.
    #[derive(Default)]
    struct Words {
        heard: Vec<u32>,
    }
    impl Transcriber for Words {
        fn push(&mut self, samples: &[f32]) {
            let word = samples[0] as u32;
            if word != 0 && self.heard.last() != Some(&word) {
                self.heard.push(word);
            }
        }
        fn partial(&mut self) -> Option<String> {
            Some(self.text())
        }
        fn text(&mut self) -> String {
            self.heard.iter().map(u32::to_string).collect::<Vec<_>>().join(" ")
        }
        fn finish(&mut self) -> String {
            let text = self.text();
            self.heard.clear();
            text
        }
    }
    /// Notices speech two frames late, like a real detector.
    #[derive(Default)]
    struct Late(usize);
    impl SpeechDetector for Late {
        fn is_speech(&mut self, frame: &[f32]) -> bool {
            self.0 = if frame[0] > 0.0 { self.0 + 1 } else { 0 };
            self.0 > 2
        }
        fn reset(&mut self) {
            self.0 = 0;
        }
    }

    struct Rig(Listener<Words, Late>, Vec<Heard>);
    impl Rig {
        fn new(mode: Mode) -> Self {
            Self(Listener::new(mode, Words::default(), Late::default()), Vec::new())
        }
        fn hear(&mut self, word: u32, ms: usize) -> &mut Self {
            for _ in 0..frames(ms) {
                self.0.frame(&[word as f32; FRAME], &mut self.1);
            }
            self
        }
        fn finals(&self) -> Vec<&str> {
            self.1
                .iter()
                .filter_map(|h| match h {
                    Heard::Final(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect()
        }
    }

    #[test]
    fn a_pause_inside_a_sentence_does_not_end_it() {
        let mut rig = Rig::new(Mode::HandsFree);
        rig.hear(0, 500).hear(1, 400).hear(0, 500).hear(2, 400);
        assert!(rig.finals().is_empty());
        assert!(rig.1.contains(&Heard::Settled("1".into())), "{:?}", rig.1);
        rig.hear(0, 800);
        assert_eq!(rig.finals(), ["1 2"]);
    }

    #[test]
    fn the_first_word_is_not_cut_off() {
        let mut rig = Rig::new(Mode::Once);
        // The detector misses all of the first, short word.
        rig.hear(0, 1000).hear(7, 40).hear(8, 300).hear(0, 800);
        assert_eq!(rig.finals(), ["7 8"]);
        assert_eq!(rig.1.iter().filter(|h| **h == Heard::Started).count(), 1);
    }

    #[test]
    fn hands_free_keeps_utterances_apart() {
        let mut rig = Rig::new(Mode::HandsFree);
        rig.hear(1, 300).hear(0, 900).hear(2, 300).hear(0, 900);
        assert_eq!(rig.finals(), ["1", "2"]);
    }

    #[test]
    fn holding_the_key_ignores_silence_until_it_is_released() {
        let mut rig = Rig::new(Mode::Hold);
        rig.hear(1, 300).hear(0, 5000).hear(2, 300);
        assert!(rig.finals().is_empty());
        rig.0.finish(&mut rig.1);
        assert_eq!(rig.finals(), ["1 2"]);
        rig.1.clear();
        rig.0.finish(&mut rig.1);
        assert_eq!(rig.1, [Heard::Nothing]);
    }

    #[test]
    fn silence_does_no_work_and_ends_a_single_utterance() {
        let mut rig = Rig::new(Mode::Once);
        rig.hear(0, 7900);
        assert!(rig.1.is_empty());
        assert!(rig.0.words.heard.is_empty());
        rig.hear(0, 200);
        assert_eq!(rig.1, [Heard::Nothing]);
    }
}
