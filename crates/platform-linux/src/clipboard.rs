//! Lends the clipboard for one paste. KDE types letters that are not on the
//! keyboard with a key that Chrome and all programs built on it ignore, so
//! those programs get such text with Ctrl+V. What the user had copied is kept in
//! memory and is back a moment later.

use std::{
    io::{Read, Write},
    os::fd::{AsFd, OwnedFd},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use updraft_platform::{Clip, PlatformError};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child,
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

use crate::bus::os;

const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
/// Tells clipboard histories, such as KDE's, not to remember this.
const PRIVATE: (&str, &[u8]) = ("x-kde-passwordManagerHint", b"secret");
/// More than this is not kept, and then the clipboard is left alone.
const MOST: usize = 64 << 20;
/// How long the old owner may take to hand over what was copied.
const HAND_OVER: Duration = Duration::from_millis(800);
/// How long a program may take to fetch the text after Ctrl+V.
const FETCH: Duration = Duration::from_millis(1500);
/// It may ask for more than one format.
const QUIET: Duration = Duration::from_millis(80);

const LENT: u8 = 0;
const PRESSED: u8 = 1;
const GIVE_BACK: u8 = 2;

/// Chrome, and programs built on it, have its files next to them.
pub(crate) fn is_chromium(pid: u32) -> bool {
    let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else { return false };
    let Some(dir) = exe.parent() else { return false };
    // Programs in a sandbox have a root of their own.
    let inside = Path::new("/proc").join(pid.to_string()).join("root");
    let inside = dir.strip_prefix("/").map(|d| inside.join(d)).unwrap_or_default();
    [dir, &inside].iter().any(|d| d.join("chrome_100_percent.pak").exists())
}

/// The text is in the clipboard until `taken` returns or this is dropped.
pub(crate) struct Loan {
    stage: Arc<AtomicU8>,
    taken: mpsc::Receiver<bool>,
}

impl Loan {
    pub fn new(text: &str) -> Result<Self, PlatformError> {
        let stage = Arc::new(AtomicU8::new(LENT));
        let (ready, is_ready) = mpsc::channel();
        let (tell, taken) = mpsc::channel();
        let (of_thread, text) = (stage.clone(), text.to_owned());
        std::thread::Builder::new()
            .name("updraft-clipboard".into())
            .spawn(move || match Keeper::lend(&text) {
                Ok(keeper) => {
                    let _ = ready.send(Ok(()));
                    if let Err(e) = keeper.run(&of_thread, &tell) {
                        tracing::warn!("the clipboard could not be given back: {e}");
                    }
                }
                Err(e) => drop(ready.send(Err(e))),
            })
            .map_err(os)?;
        is_ready.recv().map_err(os)??;
        Ok(Self { stage, taken })
    }
}

impl Clip for Loan {
    fn taken(&self) -> bool {
        self.stage.store(PRESSED, Relaxed);
        self.taken.recv_timeout(FETCH * 2).unwrap_or(false)
    }
}

impl Drop for Loan {
    fn drop(&mut self) {
        self.stage.store(GIVE_BACK, Relaxed);
    }
}

type Contents = Vec<(String, Vec<u8>)>;

#[derive(Default)]
struct State {
    seat: Option<WlSeat>,
    manager: Option<ExtDataControlManagerV1>,
    /// Offers are announced first, and then one of them becomes the clipboard.
    offers: Vec<(ExtDataControlOfferV1, Vec<String>)>,
    current: Option<ExtDataControlOfferV1>,
    /// The last time that a program fetched the text.
    fetched: Option<Instant>,
    /// The old contents are on their way back.
    returning: bool,
    /// Somebody copied something new, so there is nothing to give back.
    replaced: bool,
}

/// What a source hands out.
struct Offered {
    contents: Contents,
    /// The text for the paste, and not what the user had copied.
    ours: bool,
}

struct Keeper {
    queue: EventQueue<State>,
    state: State,
    connection: Connection,
    device: ExtDataControlDeviceV1,
    manager: ExtDataControlManagerV1,
    old: Contents,
}

impl Keeper {
    fn lend(text: &str) -> Result<Self, PlatformError> {
        let connection = Connection::connect_to_env().map_err(os)?;
        let mut queue = connection.new_event_queue();
        let handle = queue.handle();
        connection.display().get_registry(&handle, ());
        let mut state = State::default();
        queue.roundtrip(&mut state).map_err(os)?;
        let (Some(seat), Some(manager)) = (state.seat.clone(), state.manager.clone()) else {
            return Err(PlatformError::Unsupported("putting these letters into this program"));
        };
        let device = manager.get_data_device(&seat, &handle, ());
        queue.roundtrip(&mut state).map_err(os)?;
        let old = match state.current.take() {
            Some(offer) => {
                let kinds = state.offers.iter().find(|(o, _)| *o == offer);
                copy(&connection, &offer, kinds.map(|(_, k)| &k[..]).unwrap_or_default())?
            }
            None => Vec::new(),
        };
        let mut keeper = Self { queue, state, connection, device, manager, old };
        let text = TEXT.map(|kind| (kind.to_owned(), text.as_bytes().to_vec()));
        let hint = (PRIVATE.0.to_owned(), PRIVATE.1.to_vec());
        keeper.offer(Offered { contents: text.into_iter().chain([hint]).collect(), ours: true });
        // After this answer the program in front has it too.
        keeper.queue.roundtrip(&mut keeper.state).map_err(os)?;
        Ok(keeper)
    }

    fn offer(&self, what: Offered) {
        let kinds: Vec<_> = what.contents.iter().map(|(kind, _)| kind.clone()).collect();
        let source = self.manager.create_data_source(&self.queue.handle(), what);
        kinds.into_iter().for_each(|kind| source.offer(kind));
        self.device.set_selection(Some(&source));
    }

    fn run(mut self, stage: &AtomicU8, tell: &mpsc::Sender<bool>) -> Result<(), PlatformError> {
        let mut pressed: Option<Instant> = None;
        while stage.load(Relaxed) != GIVE_BACK {
            if pressed.is_none() && stage.load(Relaxed) == PRESSED {
                pressed = Some(Instant::now());
            }
            if let Some(since) = pressed {
                // A clipboard history can fetch it too, but does so earlier.
                let last = self.state.fetched.filter(|at| *at + QUIET > since);
                if last.is_some_and(|at| at.elapsed() > QUIET) || since.elapsed() > FETCH {
                    let _ = tell.send(last.is_some());
                    break;
                }
            }
            self.dispatch(Duration::from_millis(5))?;
        }
        if self.state.replaced {
            return Ok(());
        }
        self.state.returning = true;
        if self.old.is_empty() {
            self.device.set_selection(None);
            return self.connection.flush().map_err(os);
        }
        let contents = std::mem::take(&mut self.old);
        self.offer(Offered { contents, ours: false });
        // Like any program that something was copied from, until there is
        // something newer.
        while !self.state.replaced {
            self.dispatch(Duration::from_secs(3600))?;
        }
        Ok(())
    }

    fn dispatch(&mut self, limit: Duration) -> Result<(), PlatformError> {
        self.queue.dispatch_pending(&mut self.state).map_err(os)?;
        self.connection.flush().map_err(os)?;
        if let Some(guard) = self.connection.prepare_read()
            && wait(&mut [PollFd::new(&guard.connection_fd(), PollFlags::IN)], limit)?
        {
            guard.read().map_err(os)?;
        }
        self.queue.dispatch_pending(&mut self.state).map(drop).map_err(os)
    }
}

/// Returns false when the time is over.
fn wait(on: &mut [PollFd<'_>], limit: Duration) -> Result<bool, PlatformError> {
    let limit = Timespec::try_from(limit).map_err(os)?;
    match poll(on, Some(&limit)) {
        Ok(n) => Ok(n > 0),
        Err(rustix::io::Errno::INTR) => Ok(false),
        Err(e) => Err(os(e)),
    }
}

/// Reads everything that is worth keeping, all formats at the same time.
fn copy(
    connection: &Connection,
    offer: &ExtDataControlOfferV1,
    kinds: &[String],
) -> Result<Contents, PlatformError> {
    // A picture is offered in a dozen formats, all made from the same one.
    let png = kinds.iter().any(|k| k == "image/png");
    let wanted = kinds.iter().filter(|k| !png || !k.starts_with("image/") || *k == "image/png");
    let mut open: Vec<(String, std::fs::File, Vec<u8>)> = Vec::new();
    for kind in wanted {
        let (from, to) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).map_err(os)?;
        offer.receive(kind.clone(), to.as_fd());
        connection.flush().map_err(os)?;
        open.push((kind.clone(), from.into(), Vec::new()));
    }
    let (start, mut done, mut total) = (Instant::now(), Contents::new(), 0);
    let mut part = vec![0; 1 << 16];
    while !open.is_empty() {
        let left = HAND_OVER.saturating_sub(start.elapsed());
        let mut on: Vec<_> = open.iter().map(|o| PollFd::new(&o.1, PollFlags::IN)).collect();
        if left.is_zero() || !wait(&mut on, left)? {
            break;
        }
        let ready: Vec<bool> = on.iter().map(|p| !p.revents().is_empty()).collect();
        for i in (0..ready.len()).rev().filter(|i| ready[*i]) {
            let n = open[i].1.read(&mut part).map_err(os)?;
            open[i].2.extend_from_slice(&part[..n]);
            total += n;
            if n == 0 {
                let (kind, _, bytes) = open.swap_remove(i);
                done.push((kind, bytes));
            }
        }
        if total > MOST {
            return Err(PlatformError::Unsupported(
                "typing these letters here while something very large is copied",
            ));
        }
    }
    if done.is_empty() && !kinds.is_empty() {
        return Err(os("what you copied could not be kept, so nothing was changed"));
    }
    Ok(done)
}

/// On a thread of its own, because a program can take long to read a lot.
fn hand_out(bytes: Vec<u8>, to: OwnedFd) {
    std::thread::spawn(move || {
        if let Err(e) = std::fs::File::from(to).write_all(&bytes) {
            tracing::debug!("a program stopped reading the clipboard: {e}");
        }
    });
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { name, interface, .. } = event {
            if interface == WlSeat::interface().name {
                state.seat = Some(registry.bind(name, 1, handle, ()));
            } else if interface == ExtDataControlManagerV1::interface().name {
                state.manager = Some(registry.bind(name, 1, handle, ()));
            }
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::DataOffer { id } => {
                state.offers.push((id, Vec::new()));
            }
            ext_data_control_device_v1::Event::Selection { id } => state.current = id,
            _ => {}
        }
    }

    event_created_child!(State, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for State {
    fn event(
        state: &mut Self,
        offer: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event
            && let Some((_, kinds)) = state.offers.iter_mut().find(|(o, _)| o == offer)
        {
            kinds.push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, Offered> for State {
    fn event(
        state: &mut Self,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        offered: &Offered,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                let found = offered.contents.iter().find(|(kind, _)| *kind == mime_type);
                let bytes = found.map(|(_, bytes)| bytes.clone()).unwrap_or_default();
                if offered.ours && TEXT.contains(&mime_type.as_str()) {
                    state.fetched = Some(Instant::now());
                }
                hand_out(bytes, fd);
            }
            ext_data_control_source_v1::Event::Cancelled => {
                source.destroy();
                if !(offered.ours && state.returning) {
                    state.replaced = true;
                }
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(State: ignore WlSeat);
wayland_client::delegate_noop!(State: ExtDataControlManagerV1);
