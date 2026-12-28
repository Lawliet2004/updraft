//! Connects the voice thread to the agent. Spoken words can start, correct and
//! stop a task. They can never answer an approval. Replies can be read out.

use std::{
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

use serde::Serialize;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
use updraft_core::{EventKind, EventReceiver, Status as Ending, StopSource, config::VoiceSettings};
use updraft_voice::{
    correct::{Interruption, Meaning, interruption, resolve},
    listen::{Heard, Mode},
    mic::Microphone,
    models::{Model, Progress, Store, for_language, replies_for},
    speak::{Speaker, SpeakerEvent, is_part_of},
    voice::{Config, Voice, VoiceEvent},
};

use crate::service::{Problem, Service};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Switched off in the settings.
    #[default]
    Off,
    /// The speech model is not on this computer.
    NeedsModel,
    Loading,
    Ready,
    Failed,
}

/// Everything the windows show about voice.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct SpeechState {
    pub status: Status,
    /// True exactly while the microphone is open.
    pub listening: bool,
    /// The open microphone does not hear what this computer plays.
    #[serde(skip)]
    filtered: bool,
    /// A reply is being read out.
    pub speaking: bool,
    pub problem: Option<String>,
    pub download: Option<Progress>,
}

/// What the windows show about the models for the chosen language.
#[derive(Debug, Serialize)]
pub struct SpeechModel {
    /// Understands what is said.
    listens: Part,
    /// Reads replies out. Not every language has one.
    speaks: Option<Part>,
    /// Too many mistakes to be relied on.
    experimental: bool,
}

#[derive(Debug, Serialize)]
struct Part {
    name: &'static str,
    license: &'static str,
    bytes: u64,
    installed: bool,
}

/// The reply that is, or was just, read out.
struct Said {
    text: String,
    ended: Option<Instant>,
}

/// This long after a reply, its last words can still arrive at the microphone.
/// Answers to a question come right after it, so it must not be longer.
const ECHO: Duration = Duration::from_millis(400);

pub struct Speech {
    store: Store,
    service: Weak<Service>,
    changed: Box<dyn Fn(&SpeechState) + Send + Sync>,
    /// Does the same as typing it.
    submit: Box<dyn Fn(String) + Send + Sync>,
    state: Mutex<SpeechState>,
    voice: Mutex<Option<(VoiceSettings, Voice)>>,
    /// The microphone is open because the talk key is down.
    held: AtomicBool,
    speaker: Mutex<Option<Speaker>>,
    said: Mutex<Option<Said>>,
    download: Mutex<Option<CancellationToken>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Speech {
    pub fn new(
        dir: &Path,
        service: &Arc<Service>,
        changed: impl Fn(&SpeechState) + Send + Sync + 'static,
        submit: impl Fn(String) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            store: Store::new(&dir.join("speech")),
            service: Arc::downgrade(service),
            changed: Box::new(changed),
            submit: Box::new(submit),
            state: Mutex::default(),
            voice: Mutex::default(),
            held: AtomicBool::default(),
            speaker: Mutex::default(),
            said: Mutex::default(),
            download: Mutex::default(),
        })
    }

    pub fn state(&self) -> SpeechState {
        locked(&self.state).clone()
    }

    pub fn model(&self) -> Option<SpeechModel> {
        let language = self.service.upgrade()?.settings().voice.language;
        let part = |m: &Model, installed| Part {
            name: m.name,
            license: m.license,
            bytes: m.bytes,
            installed,
        };
        let model = for_language(&language);
        Some(SpeechModel {
            listens: part(model, self.store.is_ready(model)),
            speaks: replies_for(&language).map(|m| part(m, self.store.has_replies(m))),
            experimental: model.languages == ["bn"],
        })
    }

    fn change(&self, f: impl FnOnce(&mut SpeechState)) {
        let mut state = locked(&self.state);
        let before = state.clone();
        f(&mut state);
        let after = state.clone();
        drop(state);
        if before != after {
            (self.changed)(&after);
        }
    }

    /// Makes everything match the settings. Call it after each change.
    pub fn apply_settings(self: &Arc<Self>) {
        let Some(service) = self.service.upgrade() else { return };
        let settings = service.settings();
        let wanted = settings.voice;
        self.apply_replies(&wanted);
        let mut voice = locked(&self.voice);
        if !wanted.enabled || !settings.privacy_accepted {
            drop(voice.take());
            return self
                .change(|s| *s = SpeechState { download: s.download, ..Default::default() });
        }
        let model = for_language(&wanted.language);
        if !self.store.is_ready(model) {
            drop(voice.take());
            return self.change(|s| {
                *s = SpeechState {
                    status: Status::NeedsModel,
                    download: s.download,
                    ..Default::default()
                };
            });
        }
        // Switching hands-free on or off does not need new models.
        let same = |old: &VoiceSettings| {
            old.language == wanted.language && old.microphone == wanted.microphone
        };
        if voice.as_ref().is_some_and(|(old, _)| same(old)) && self.state().status != Status::Failed
        {
            if let Some((old, voice)) = &mut *voice {
                if old.hands_free && !wanted.hands_free {
                    voice.close();
                }
                *old = wanted;
            }
            return;
        }
        drop(voice.take());
        self.change(|s| {
            *s = SpeechState { status: Status::Loading, ..Default::default() };
        });
        let me = Arc::downgrade(self);
        let ears = Mutex::new(Ears::default());
        // Called on the voice thread, so it must not wait for that thread.
        let runtime = tauri::async_runtime::handle();
        let on = move |event| {
            if let Some(me) = me.upgrade() {
                me.hear(event, &mut locked(&ears), &runtime);
            }
        };
        let config = Config {
            model: self.store.folder(model),
            kind: model.kind,
            detector: self.store.detector(),
            stop_word: self.store.stop_word(),
            language: wanted.language.clone(),
            // Leaves most of the processor to the app that is being controlled.
            threads: 2,
        };
        let source = Box::new(Microphone(wanted.microphone.clone()));
        *voice = Some((wanted, Voice::start(config, source, on)));
    }

    // ---- Replies ----------------------------------------------------------

    fn apply_replies(self: &Arc<Self>, wanted: &VoiceSettings) {
        let model = replies_for(&wanted.language)
            .filter(|m| wanted.enabled && wanted.spoken_replies && self.store.has_replies(m));
        let mut speaker = locked(&self.speaker);
        match model {
            None => drop(speaker.take()),
            Some(_) if speaker.is_some() => {}
            Some(model) => {
                let me = Arc::downgrade(self);
                *speaker = Some(Speaker::start(self.store.folder(model), move |event| {
                    let Some(me) = me.upgrade() else { return };
                    match event {
                        SpeakerEvent::Speaking(speaking) => {
                            tracing::debug!("speaking: {speaking}");
                            if let Some(said) = &mut *locked(&me.said) {
                                said.ended = (!speaking).then(Instant::now);
                            }
                            me.change(|s| s.speaking = speaking);
                        }
                        SpeakerEvent::Failed(problem) => {
                            tracing::warn!("replies: {problem}");
                            me.change(|s| s.problem = Some(problem));
                        }
                    }
                }));
            }
        }
    }

    /// Reads out what a task says, for as long as the app runs.
    pub async fn follow(self: Arc<Self>, mut events: EventReceiver) {
        let mut replies = Replies::default();
        loop {
            match events.recv().await {
                Ok(event) => {
                    if matches!(event.kind, EventKind::Stopped { .. }) {
                        self.hush();
                    } else if let Some(text) = replies.after(event.kind) {
                        self.say(&text);
                    }
                }
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    }

    fn say(&self, text: &str) {
        let state = self.state();
        // It would take its own words for the user's.
        if state.listening && !state.filtered {
            return;
        }
        if let Some(speaker) = &*locked(&self.speaker) {
            *locked(&self.said) = Some(Said { text: text.into(), ended: None });
            speaker.say(text);
        }
    }

    pub fn hush(&self) {
        if let Some(speaker) = &*locked(&self.speaker) {
            speaker.hush();
        }
    }

    /// What was read out when the user began to speak.
    fn talked_over(&self) -> Option<String> {
        let said = locked(&self.said);
        let said = said.as_ref()?;
        let recent = said.ended.is_none_or(|t| t.elapsed() < ECHO);
        recent.then(|| said.text.clone())
    }

    fn hear(
        self: &Arc<Self>,
        event: VoiceEvent,
        ears: &mut Ears,
        runtime: &tauri::async_runtime::RuntimeHandle,
    ) {
        let Some(service) = self.service.upgrade() else { return };
        let heard = match event {
            VoiceEvent::Ready => return self.change(|s| s.status = Status::Ready),
            VoiceEvent::Opened { filtered } => {
                tracing::debug!("microphone: on, filtered: {filtered}");
                let settings = service.settings().voice;
                let silent = settings.hands_free && settings.spoken_replies && !filtered;
                return self.change(|s| {
                    (s.listening, s.filtered) = (true, filtered);
                    s.problem = silent.then(|| NO_FILTER.into());
                });
            }
            VoiceEvent::Silent => {
                tracing::debug!("microphone: nothing comes from it");
                return self.change(|s| s.problem = Some(MUTED.into()));
            }
            VoiceEvent::Closed => {
                tracing::debug!("microphone: off");
                return self.change(|s| (s.listening, s.filtered) = (false, false));
            }
            VoiceEvent::Failed(problem) => {
                tracing::warn!("voice: {problem}");
                return self.change(|s| {
                    // A missing microphone does not make the model useless.
                    if s.status == Status::Loading {
                        s.status = Status::Failed;
                    }
                    s.problem = Some(problem);
                });
            }
            VoiceEvent::Heard(heard) => heard,
        };
        if heard == Heard::Started {
            // First of all, because the first words are hard to understand
            // while something else is being said.
            ears.over = self.talked_over();
            self.hush();
            self.change(|s| s.problem = None);
        }
        let hands_free = service.settings().voice.hands_free;
        for act in ears.hear(heard, service.is_busy(), !hands_free) {
            match act {
                Act::Show(event) => {
                    service.bus.publish(None, event);
                }
                Act::WarmUp => {
                    let service = service.clone();
                    runtime.spawn(async move { service.warm_up().await });
                }
                Act::Stop => service.stop(StopSource::Voice),
                Act::Hold => service.hold(),
                Act::Submit(text) => (self.submit)(text),
                Act::Ask(why) => self.change(|s| s.problem = Some(why.into())),
            }
        }
    }

    // ---- Listening --------------------------------------------------------

    fn with_voice(&self, f: impl FnOnce(&VoiceSettings, &Voice)) {
        if let Some((settings, voice)) = &*locked(&self.voice) {
            f(settings, voice);
        }
    }

    /// The talk key went down.
    pub fn press(&self) {
        self.hush();
        // In hands-free mode it is listening already.
        if !self.state().listening {
            self.held.store(true, SeqCst);
            self.with_voice(|_, voice| voice.listen(Mode::Hold));
        }
    }

    /// The talk key went up.
    pub fn release(&self) {
        if self.held.swap(false, SeqCst) {
            self.with_voice(|_, voice| voice.finish());
        }
    }

    /// The bar goes away. Without it nobody could see that the microphone is on.
    pub fn close(&self) {
        self.hush();
        self.with_voice(|_, voice| voice.close());
    }

    /// The microphone button: starts listening, or mutes.
    pub fn toggle(&self) {
        let listening = self.state().listening;
        self.with_voice(|settings, voice| {
            if listening {
                voice.close();
            } else {
                self.hush();
                voice.listen(if settings.hands_free { Mode::HandsFree } else { Mode::Once });
            }
        });
    }

    // ---- The model --------------------------------------------------------

    /// Only called when the user clicks the button that names the size.
    pub async fn download(self: &Arc<Self>) -> Result<(), Problem> {
        let Some(service) = self.service.upgrade() else { return Ok(()) };
        let voice = service.settings().voice;
        let mut models = vec![for_language(&voice.language)];
        if voice.spoken_replies {
            models.extend(replies_for(&voice.language));
        }
        let cancel = CancellationToken::new();
        {
            let mut current = locked(&self.download);
            if current.is_some() {
                return Ok(());
            }
            *current = Some(cancel.clone());
        }
        let total = models.iter().map(|m| m.bytes).sum();
        self.change(|s| s.download = Some(Progress { done: 0, total }));
        let shown = Mutex::new(0);
        let progress = |p: Progress| {
            // The windows do not need more than one step in a hundred.
            let percent = p.done * 100 / p.total.max(1);
            if std::mem::replace(&mut *locked(&shown), percent) != percent {
                self.change(|s| s.download = Some(p));
            }
        };
        let result = tokio::select! {
            () = cancel.cancelled() => Ok(()),
            r = self.store.download(&models, progress) => r,
        };
        *locked(&self.download) = None;
        self.change(|s| s.download = None);
        self.apply_settings();
        result.map_err(|e| Problem { code: "speech", text: e.to_string() })
    }

    /// What has arrived so far is kept, so that it can go on later.
    pub fn cancel_download(&self) {
        if let Some(cancel) = &*locked(&self.download) {
            cancel.cancel();
        }
    }

    pub fn remove_model(self: &Arc<Self>) -> Result<(), Problem> {
        let Some(service) = self.service.upgrade() else { return Ok(()) };
        let language = service.settings().voice.language;
        // Closed first: Windows does not delete files that are in use.
        drop(locked(&self.voice).take());
        drop(locked(&self.speaker).take());
        let models = std::iter::once(for_language(&language)).chain(replies_for(&language));
        let result = { models }.try_for_each(|m| self.store.remove(m));
        self.apply_settings();
        Ok(result?)
    }
}

// ---- What is read out ------------------------------------------------------

/// Simple commands such as "scroll down" need no words when they worked.
#[derive(Default)]
struct Replies {
    /// The task is more than a simple command.
    model: bool,
}

impl Replies {
    fn after(&mut self, event: EventKind) -> Option<String> {
        match event {
            EventKind::ModelRequest { .. } => {
                self.model = true;
                None
            }
            EventKind::QuestionAsked { question, .. } => Some(question),
            EventKind::TaskEnded { status, summary, .. } => {
                let worth = std::mem::take(&mut self.model) || status == Ending::CouldNotDo;
                (worth && status != Ending::Stopped).then_some(summary)
            }
            _ => None,
        }
    }
}

// ---- What the words lead to ------------------------------------------------

#[derive(Debug, PartialEq)]
enum Act {
    Show(EventKind),
    WarmUp,
    Stop,
    Hold,
    Submit(String),
    /// Nothing can be done with what was heard, and the user should know why.
    Ask(&'static str),
}

const UNCLEAR: &str = "That could have been my own voice. Please say it again.";
const MISSED: &str = "I did not catch that. Please say it again.";
const MUTED: &str = "No sound comes from the microphone. Is it muted?";
const NO_FILTER: &str = "Replies are not read out while the microphone is on, because this \
    system has no echo filter for it.";

#[derive(Default)]
struct Ears {
    /// This utterance has already stopped or held the task.
    interrupted: Option<Interruption>,
    /// The reply that this utterance interrupted.
    over: Option<String>,
}

impl Ears {
    /// `asked`: the user pressed something in order to speak.
    fn hear(&mut self, heard: Heard, busy: bool, asked: bool) -> Vec<Act> {
        match heard {
            Heard::Started => {
                self.interrupted = None;
                vec![Act::WarmUp]
            }
            Heard::Stop if busy && self.interrupted != Some(Interruption::Stop) => {
                self.interrupted = Some(Interruption::Stop);
                vec![Act::Stop]
            }
            Heard::Stop => Vec::new(),
            Heard::Partial(text) | Heard::Settled(text) => {
                let mut acts = self.interrupt(&text, busy);
                acts.push(Act::Show(EventKind::TranscriptPartial { text }));
                acts
            }
            Heard::Nothing => {
                let mut acts = vec![Act::Show(EventKind::TranscriptFinal { text: String::new() })];
                // They wanted something, and it may have been "stop".
                if self.interrupted.take().is_none() && busy && asked {
                    acts.push(Act::Hold);
                }
                // They silenced a reply in order to say something.
                if self.over.take().is_some() {
                    acts.push(Act::Ask(MISSED));
                }
                acts
            }
            Heard::Final(text) => {
                let mut acts = self.interrupt(&text, busy);
                acts.push(Act::Show(EventKind::TranscriptFinal { text: text.clone() }));
                // "Stop" has done all it should. The rest of the words may only
                // be about why.
                if self.interrupted.take() != Some(Interruption::Stop)
                    && let Meaning::Do(text) = resolve(&text)
                {
                    let own = self.over.take().is_some_and(|reply| is_part_of(&text, &reply));
                    acts.push(if own { Act::Ask(UNCLEAR) } else { Act::Submit(text) });
                }
                acts
            }
        }
    }

    /// Reacts to the first words, long before the sentence is over.
    fn interrupt(&mut self, text: &str, busy: bool) -> Vec<Act> {
        let now = interruption(text).filter(|_| busy);
        if now.is_none() || now == self.interrupted || self.interrupted == Some(Interruption::Stop)
        {
            return Vec::new();
        }
        self.interrupted = now;
        vec![if now == Some(Interruption::Stop) { Act::Stop } else { Act::Hold }]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acts(busy: bool, heard: &[Heard]) -> Vec<Act> {
        let mut ears = Ears::default();
        let all = heard.iter().flat_map(|h| ears.hear(h.clone(), busy, true));
        all.filter(|a| !matches!(a, Act::Show(_) | Act::WarmUp)).collect()
    }
    fn partial(text: &str) -> Heard {
        Heard::Partial(text.into())
    }
    fn last(text: &str) -> Heard {
        Heard::Final(text.into())
    }

    #[test]
    fn nothing_happens_before_the_sentence_is_over() {
        let heard = [
            Heard::Started,
            partial("click"),
            partial("click A"),
            Heard::Settled("click A".into()),
            partial("click A no wait"),
        ];
        assert!(acts(false, &heard).is_empty());
        let mut heard = heard.to_vec();
        heard.push(last("click A, no wait, click B"));
        assert_eq!(acts(false, &heard), [Act::Submit("click B".into())]);
    }

    #[test]
    fn stop_works_on_the_first_word_and_only_once() {
        let heard = [Heard::Started, partial("stop"), partial("stop it now"), last("Stop it now.")];
        assert_eq!(acts(true, &heard), [Act::Stop]);
        // Without a task there is nothing to stop. The text goes the normal way.
        assert_eq!(acts(false, &heard), [Act::Submit("Stop it now.".into())]);
    }

    #[test]
    fn the_stop_word_stops_even_if_no_words_are_understood() {
        assert_eq!(acts(true, &[Heard::Started, Heard::Stop, Heard::Nothing]), [Act::Stop]);
        assert_eq!(acts(true, &[Heard::Stop, partial("stop"), last("Stop.")]), [Act::Stop]);
        assert!(acts(false, &[Heard::Stop]).is_empty());
        // Said something during a task, but nobody knows what.
        assert_eq!(acts(true, &[Heard::Started, Heard::Nothing]), [Act::Hold]);
        assert!(acts(false, &[Heard::Started, Heard::Nothing]).is_empty());
        // Noise in hands-free mode must not disturb the task.
        assert!(!Ears::default().hear(Heard::Nothing, true, false).contains(&Act::Hold));
    }

    #[test]
    fn a_correction_holds_the_task_and_then_changes_it() {
        let heard = [partial("no"), partial("no the other"), last("No, the other one.")];
        assert_eq!(acts(true, &heard), [Act::Hold, Act::Submit("No, the other one.".into())]);
        // Taken back without saying what to do instead: it stays on hold.
        assert_eq!(acts(true, &[partial("wait"), last("Wait.")]), [Act::Hold]);
    }

    #[test]
    fn wait_can_still_become_stop() {
        let heard = [partial("wait"), last("wait, stop")];
        assert_eq!(acts(true, &heard), [Act::Hold]);
        let heard = [partial("no"), partial("stop"), last("stop")];
        assert_eq!(acts(true, &heard), [Act::Hold, Act::Stop]);
    }

    #[test]
    fn only_answers_are_read_out() {
        let end = |status, summary: &str| EventKind::TaskEnded {
            status,
            summary: summary.into(),
            evidence: String::new(),
        };
        let mut replies = Replies::default();
        assert_eq!(replies.after(end(Ending::Done, "Scroll down")), None);
        let failed = replies.after(end(Ending::CouldNotDo, "There is no such app."));
        assert_eq!(failed.as_deref(), Some("There is no such app."));
        replies.model = true;
        assert_eq!(replies.after(end(Ending::Stopped, "Stopped.")), None);
        replies.model = true;
        assert!(replies.after(end(Ending::Done, "It is 1,184 km long.")).is_some());
    }

    #[test]
    fn its_own_voice_is_never_a_command() {
        let over = |text: &str| {
            let reply = Some("Should I send it, or delete the draft?".into());
            let mut ears = Ears { over: reply, ..Default::default() };
            let mut acts = ears.hear(last(text), false, false);
            // The next utterance has nothing to do with that reply.
            acts.extend(ears.hear(last(text), false, false));
            acts.retain(|a| !matches!(a, Act::Show(_)));
            acts
        };
        let again = Act::Submit("Delete the draft.".into());
        assert_eq!(over("Delete the draft."), [Act::Ask(UNCLEAR), again]);
        let mut ears = Ears { over: Some("Done.".into()), ..Default::default() };
        assert!(ears.hear(Heard::Nothing, false, false).contains(&Act::Ask(MISSED)));
        assert!(!ears.hear(Heard::Nothing, false, false).contains(&Act::Ask(MISSED)));
        let own = Act::Submit("Yes, send it.".into());
        assert_eq!(over("Yes, send it.")[0], own);
    }

    #[test]
    fn the_next_sentence_starts_fresh() {
        let heard = [last("stop"), Heard::Started, partial("stop"), last("stop")];
        assert_eq!(acts(true, &heard), [Act::Stop, Act::Stop]);
        assert_eq!(acts(true, &[last("also add Ravi")]), [Act::Submit("also add Ravi".into())]);
    }
}
