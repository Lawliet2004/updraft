//! Tells that the user did something, but not what. Wayland programs may not
//! see input that is not for them, and this app does not want to.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Instant,
};

use tokio::sync::mpsc::UnboundedSender;
use updraft_platform::{Key, PlatformError};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

use self::keystate::org_kde_kwin_keystate::{self, OrgKdeKwinKeystate};
use crate::{bus::os, portal::Sent};

/// KWin tells installed apps whether Ctrl, Alt and Meta are down. No letters.
#[allow(clippy::all, clippy::pedantic, missing_docs, reason = "made by a tool")]
mod keystate {
    use wayland_client;

    use self::__interfaces::*;

    pub mod __interfaces {
        wayland_scanner::generate_interfaces!("protocols/keystate.xml");
    }
    wayland_scanner::generate_client_code!("protocols/keystate.xml");
}

/// After this long without input the next one is reported again.
const SILENCE_MS: u32 = 5;

pub(crate) struct Idle {
    end: Arc<AtomicBool>,
    connection: Connection,
}

struct State {
    seat: Option<WlSeat>,
    notifier: Option<ExtIdleNotifierV1>,
    keys: Option<OrgKdeKwinKeystate>,
    sent: Arc<Sent>,
    report: UnboundedSender<Sign>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Sign {
    /// Something happened after a silence.
    Input(Instant),
    /// The user pressed Ctrl, Alt or Meta.
    Modifier,
}

impl Idle {
    pub fn start(sent: Arc<Sent>, report: UnboundedSender<Sign>) -> Result<Self, PlatformError> {
        let connection = Connection::connect_to_env().map_err(os)?;
        let mut queue: EventQueue<State> = connection.new_event_queue();
        let handle = queue.handle();
        connection.display().get_registry(&handle, ());
        let mut state = State { seat: None, notifier: None, keys: None, sent, report };
        queue.roundtrip(&mut state).map_err(os)?;
        let (Some(seat), Some(notifier)) = (&state.seat, &state.notifier) else {
            return Err(PlatformError::Unsupported("noticing when you use the mouse or keyboard"));
        };
        // The second kind also reports while a video keeps the screen awake.
        if notifier.version() >= 2 {
            notifier.get_input_idle_notification(SILENCE_MS, seat, &handle, ());
        } else {
            notifier.get_idle_notification(SILENCE_MS, seat, &handle, ());
        }
        match &state.keys {
            Some(keys) => keys.fetchStates(),
            None => tracing::info!("the app is not installed, so Ctrl is noticed a little later"),
        }
        queue.roundtrip(&mut state).map_err(os)?;
        let end = Arc::new(AtomicBool::new(false));
        let ending = end.clone();
        std::thread::Builder::new()
            .name("updraft-user".into())
            .spawn(move || {
                while !ending.load(Relaxed) {
                    if let Err(e) = queue.blocking_dispatch(&mut state) {
                        tracing::warn!("the desktop connection ended: {e}");
                        return;
                    }
                }
            })
            .map_err(os)?;
        Ok(Self { end, connection })
    }
}

impl Drop for Idle {
    fn drop(&mut self) {
        self.end.store(true, Relaxed);
        // Any answer wakes the thread up, and then it ends.
        if self.connection.display().sync(&self.wake(), ()).is_alive() {
            let _ = self.connection.flush();
        }
    }
}

impl Idle {
    fn wake(&self) -> QueueHandle<State> {
        self.connection.new_event_queue().handle()
    }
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
        if let wl_registry::Event::Global { name, interface, version } = event {
            if interface == WlSeat::interface().name {
                state.seat = Some(registry.bind(name, 1, handle, ()));
            } else if interface == OrgKdeKwinKeystate::interface().name && version >= 5 {
                state.keys = Some(registry.bind(name, 5, handle, ()));
            } else if interface == ExtIdleNotifierV1::interface().name {
                state.notifier = Some(registry.bind(name, version.min(2), handle, ()));
            }
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, ext_idle_notification_v1::Event::Resumed) {
            // The watcher may just have ended.
            let _ = state.report.send(Sign::Input(Instant::now()));
        }
    }
}

impl Dispatch<OrgKdeKwinKeystate, ()> for State {
    fn event(
        state: &mut Self,
        _: &OrgKdeKwinKeystate,
        event: org_kde_kwin_keystate::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        const PRESSED: u32 = 3;
        let org_kde_kwin_keystate::Event::StateChanged { key, state: now } = event;
        let key = match key {
            3 => Key::Alt,
            4 => Key::Ctrl,
            6 => Key::Meta,
            // Shift does not turn a letter into a shortcut.
            _ => return,
        };
        // Set right here, so that the next letter already waits.
        if state.sent.user_modifier(key, now == PRESSED) {
            let _ = state.report.send(Sign::Modifier);
        }
    }
}

wayland_client::delegate_noop!(State: ignore WlSeat);
wayland_client::delegate_noop!(State: ExtIdleNotifierV1);
wayland_client::delegate_noop!(State: ignore wayland_client::protocol::wl_callback::WlCallback);
