//! The microphone through PipeWire. If wanted, without the sound that comes from
//! this computer's own loudspeaker, so that the app does not hear itself. The
//! filter lives in this process and changes nothing in the system's settings.

use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{CString, c_char},
    ptr,
    rc::Rc,
    sync::mpsc,
    thread::JoinHandle,
    time::Duration,
};

use pipewire as pw;
use pw::{
    spa::{
        param::audio::{AudioFormat, AudioInfoRaw},
        pod::{Object, Pod, Value, serialize::PodSerializer},
        utils::{Direction, SpaTypes},
    },
    stream::{StreamFlags, StreamState},
};

use crate::{RATE, VoiceError, voice::Sound};

const LIMIT: Duration = Duration::from_secs(3);

fn failed(e: impl ToString) -> VoiceError {
    VoiceError::Microphone(e.to_string())
}

struct Node {
    /// For the system.
    name: String,
    /// For people.
    description: String,
}

/// Asks PipeWire for its microphones.
fn sources(
    main: &pw::main_loop::MainLoopRc,
    core: &pw::core::CoreRc,
) -> Result<Vec<Node>, pw::Error> {
    let found = Rc::new(RefCell::new(Vec::new()));
    let registry = core.get_registry_rc()?;
    let to = found.clone();
    let _listener = registry
        .add_listener_local()
        .global(move |global| {
            let Some(props) = global.props else { return };
            let class = props.get("media.class").unwrap_or_default();
            if let Some(name) = props.get("node.name")
                && class.starts_with("Audio/Source")
            {
                let description = props.get("node.description").unwrap_or(name);
                to.borrow_mut().push(Node { name: name.into(), description: description.into() });
            }
        })
        .register();
    let end = core.sync(0)?;
    let quit = main.clone();
    let _done = core
        .add_listener_local()
        .done(move |id, seq| {
            if id == pw::core::PW_ID_CORE && seq == end {
                quit.quit();
            }
        })
        .register();
    main.run();
    Ok(found.take())
}

/// Their names, or `None` if this system has no PipeWire.
pub fn microphones() -> Option<Vec<String>> {
    // Its own thread: the main loop of PipeWire belongs to one.
    let asked = std::thread::spawn(|| -> Result<Vec<Node>, pw::Error> {
        pw::init();
        let main = pw::main_loop::MainLoopRc::new(None)?;
        let core = pw::context::ContextRc::new(&main, None)?.connect_rc(None)?;
        sources(&main, &core)
    });
    let nodes = asked.join().ok()?.ok()?;
    Some(nodes.into_iter().map(|n| n.description).collect())
}

pub struct Capture {
    quit: pw::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Returns when sound really arrives. `echo` asks for the filter, and fails
    /// if there is none, instead of giving the plain microphone.
    pub fn open(name: Option<&str>, echo: bool, to: Sound) -> Result<Self, VoiceError> {
        let (quit, asked) = pw::channel::channel();
        let (ready, started) = mpsc::sync_channel(1);
        let name = name.map(str::to_owned);
        let thread = std::thread::Builder::new()
            .name("microphone".into())
            .spawn(move || {
                if let Err(e) = run(name.as_deref(), echo, &to, asked, &ready) {
                    // Whoever waits hears it first, otherwise the voice thread.
                    if ready.try_send(Err(e.clone())).is_err() {
                        to.failed(e);
                    }
                }
            })
            .map_err(failed)?;
        let mut capture = Self { quit, thread: Some(thread) };
        if let Ok(result) = started.recv_timeout(LIMIT) {
            return result.map(|()| capture);
        }
        // PipeWire does not answer, so waiting for the thread could take forever.
        capture.thread = None;
        Err(failed("it did not start"))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // Fails only when the thread has ended.
        let _ = self.quit.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Loads PipeWire's echo filter into this process.
fn filter_echo(
    context: &pw::context::ContextRc,
    microphone: Option<&str>,
    own: &str,
) -> Result<(), VoiceError> {
    // Names come from the system, but could still hold a quote.
    let target = microphone
        .map(|name| format!("target.object = \"{}\"", name.replace(['"', '\\'], "")))
        .unwrap_or_default();
    let args = format!(
        r#"{{
            library.name = aec/libspa-aec-webrtc
            aec.args = {{
                webrtc.noise_suppression = false
                webrtc.transient_suppression = false
                webrtc.gain_control = false
            }}
            monitor.mode = true
            audio.rate = 48000
            audio.channels = 1
            audio.position = [ MONO ]
            capture.props = {{ node.name = "{own}.in" node.description = "Updraft" {target} }}
            source.props = {{
                node.name = "{own}" node.description = "Updraft (without echo)"
                priority.session = 1 priority.driver = 1
            }}
            sink.props = {{ node.name = "{own}.echo" node.description = "Updraft" }}
        }}"#
    );
    let args = CString::new(args).map_err(failed)?;
    let module: &[u8] = b"libpipewire-module-echo-cancel\0";
    // SAFETY: the context is alive, both texts end in zero, and PipeWire copies
    // them. The module belongs to the context and ends with it.
    let module = unsafe {
        pw::sys::pw_context_load_module(
            context.as_raw_ptr(),
            module.as_ptr().cast::<c_char>(),
            args.as_ptr(),
            ptr::null_mut(),
        )
    };
    if module.is_null() { Err(failed("the echo filter is not installed")) } else { Ok(()) }
}

const OWN: &str = "updraft.voice.";
const GONE: &str = "it is not connected any more";

/// Ends everything when the microphone is pulled out. The filter alone would go
/// on and send silence.
fn watch(
    main: &pw::main_loop::MainLoopRc,
    core: &pw::core::CoreRc,
    wanted: Option<String>,
    to: Sound,
) -> Result<impl Sized + use<>, pw::Error> {
    let registry = core.get_registry_rc()?;
    let known = Rc::new(RefCell::new(HashMap::<u32, String>::new()));
    let (all, main) = (known.clone(), main.clone());
    let listener = registry
        .add_listener_local()
        .global(move |global| {
            let Some(props) = global.props else { return };
            if props.get("media.class").is_some_and(|c| c.starts_with("Audio/Source"))
                && let Some(name) = props.get("node.name")
                && !name.starts_with(OWN)
            {
                all.borrow_mut().insert(global.id, name.into());
            }
        })
        .global_remove(move |id| {
            let mut known = known.borrow_mut();
            let Some(name) = known.remove(&id) else { return };
            // Without a wish, the system takes the next one.
            if wanted.as_ref().map_or(known.is_empty(), |w| *w == name) {
                to.failed(failed(GONE));
                main.quit();
            }
        })
        .register();
    Ok((listener, registry))
}

fn run(
    microphone: Option<&str>,
    echo: bool,
    to: &Sound,
    asked: pw::channel::Receiver<()>,
    ready: &mpsc::SyncSender<Result<(), VoiceError>>,
) -> Result<(), VoiceError> {
    pw::init();
    let main = pw::main_loop::MainLoopRc::new(None).map_err(failed)?;
    let context = pw::context::ContextRc::new(&main, None).map_err(failed)?;
    let core = context.connect_rc(None).map_err(failed)?;
    let nodes = sources(&main, &core).map_err(failed)?;
    let mut target = match microphone {
        None if nodes.is_empty() => return Err(failed("none was found")),
        None => None,
        Some(wanted) => Some(
            nodes
                .iter()
                .find(|n| n.description == wanted)
                .map(|n| n.name.clone())
                .ok_or_else(|| failed(format!("\"{wanted}\" is not connected")))?,
        ),
    };
    let _gone = watch(&main, &core, target.clone(), to.clone()).map_err(failed)?;
    if echo {
        let own = format!("{OWN}{}", std::process::id());
        filter_echo(&context, target.as_deref(), &own)?;
        // Before it is there, the system would connect the plain microphone.
        let mut there = false;
        for _ in 0..40 {
            there = sources(&main, &core).map_err(failed)?.iter().any(|n| n.name == own);
            if there {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if !there {
            return Err(failed("the echo filter did not start"));
        }
        target = Some(own);
    }

    let mut props = pw::properties::properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Communication",
        *pw::keys::NODE_NAME => "updraft",
        *pw::keys::NODE_DESCRIPTION => "Updraft",
        *pw::keys::NODE_LATENCY => "256/16000",
    };
    if let Some(target) = target {
        props.insert("target.object", target);
        // Never another microphone than the wanted one.
        props.insert("node.dont-fallback", "true");
    }
    let stream = pw::stream::StreamRc::new(core, "updraft", props).map_err(failed)?;
    let (sound, broken, open, quit) = (to.clone(), to.clone(), ready.clone(), main.clone());
    let _listener = stream
        .add_local_listener::<()>()
        .state_changed(move |_, (), _, new| match new {
            StreamState::Streaming => {
                // Only the first time is somebody waiting.
                let _ = open.try_send(Ok(()));
            }
            StreamState::Error(e) => {
                tracing::info!("microphone: {e}");
                let gone = || failed(GONE);
                if open.try_send(Err(gone())).is_err() {
                    broken.failed(gone());
                }
                quit.quit();
            }
            _ => {}
        })
        .process(move |stream, ()| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let Some(data) = buffer.datas_mut().first_mut() else { return };
            let (from, size) = (data.chunk().offset() as usize, data.chunk().size() as usize);
            if let Some(bytes) = data.data().and_then(|d| d.get(from..from + size)) {
                let samples = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b));
                sound.send(samples.collect());
            }
        })
        .register()
        .map_err(failed)?;
    let format = format();
    let mut params = [Pod::from_bytes(&format).ok_or_else(|| failed("no sound format"))?];
    stream
        .connect(
            Direction::Input,
            None,
            StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(failed)?;
    let quit = main.clone();
    let _asked = asked.attach(main.loop_(), move |()| quit.quit());
    main.run();
    Ok(())
}

/// One channel at our own rate. PipeWire converts everything else.
fn format() -> Vec<u8> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::F32LE);
    info.set_rate(RATE);
    info.set_channels(1);
    let object = Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: pw::spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(object))
        .map(|(c, _)| c.into_inner())
        .unwrap_or_default()
}
