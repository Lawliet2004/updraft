//! Shortcuts that work in every window, through KDE's own shortcut service.
//! The user finds them in the system settings under this app's name.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use futures_util::StreamExt;
use updraft_platform::{Chord, PlatformError};
use zbus::{MatchRule, MessageStream, OwnedObjectPath};

use crate::{
    bus::{Bus, CALL, call, os},
    keys,
};

const SERVICE: (&str, &str, &str) =
    ("org.kde.kglobalaccel", "/kglobalaccel", "org.kde.KGlobalAccel");
const COMPONENT: &str = "org.kde.kglobalaccel.Component";
const APP: &str = "updraft";
/// `SetPresent | NoAutoloading`: active now, with our keys and not older ones.
const FLAGS: u32 = 2 | 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Down,
    Up,
}

type Action = Arc<dyn Fn(Press) + Send + Sync>;

/// Clones share the same shortcuts. They end with the last clone.
#[derive(Clone)]
pub struct Shortcuts(Arc<Inner>);

struct Inner {
    bus: Bus,
    /// Told apart from other copies of this app, such as a test.
    component: String,
    actions: Arc<Mutex<HashMap<String, Action>>>,
    listening: Mutex<bool>,
}

impl Shortcuts {
    pub(crate) fn new(bus: &Bus, part: &str) -> Self {
        let component = if part.is_empty() { APP.into() } else { format!("{APP}-{part}") };
        let inner = Inner {
            bus: bus.clone(),
            component,
            actions: Arc::default(),
            listening: Mutex::default(),
        };
        Self(Arc::new(inner))
    }

    /// Fails when another program already uses these keys.
    pub fn set(
        &self,
        name: &str,
        title: &str,
        chord: &Chord,
        action: impl Fn(Press) + Send + Sync + 'static,
    ) -> Result<(), PlatformError> {
        let inner = &self.0;
        let id = [&inner.component, name, "Updraft", title].map(String::from);
        let (connection, component) = (inner.bus.session.clone(), inner.component.clone());
        // A key sequence of up to four steps. We use one.
        let keys = (vec![keys::qt(chord), 0, 0, 0],);
        let set = inner.bus.wait(CALL, async move {
            let free: bool =
                call(&connection, SERVICE, "globalShortcutAvailable", &(&keys, &component)).await?;
            if !free {
                return Ok(false);
            }
            call::<_, ()>(&connection, SERVICE, "doRegister", &(id.to_vec(),)).await?;
            let body = (id.to_vec(), vec![keys.clone()], FLAGS);
            let got: Vec<(Vec<i32>,)> =
                call(&connection, SERVICE, "setShortcutKeys", &body).await?;
            Ok::<_, zbus::Error>(got == [keys])
        })?;
        if !set.map_err(os)? {
            return Err(os(format!("{chord} is already used by another program")));
        }
        self.lock().insert(name.to_owned(), Arc::new(action));
        self.listen()
    }

    /// The keys work normally again.
    pub fn remove(&self, name: &str) {
        if self.lock().remove(name).is_some() {
            self.0.unregister(name);
        }
    }

    pub fn clear(&self) {
        let names: Vec<String> = self.lock().drain().map(|(name, _)| name).collect();
        names.iter().for_each(|n| self.0.unregister(n));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Action>> {
        self.0.actions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The service has an object for this app only after the first shortcut.
    fn listen(&self) -> Result<(), PlatformError> {
        let mut listening = self.0.listening.lock().unwrap_or_else(PoisonError::into_inner);
        if *listening {
            return Ok(());
        }
        let (connection, component) = (self.0.bus.session.clone(), self.0.component.clone());
        let mut signals = self
            .0
            .bus
            .wait(CALL, async move {
                let path: OwnedObjectPath =
                    call(&connection, SERVICE, "getComponent", &component).await?;
                let rule = MatchRule::builder()
                    .msg_type(zbus::message::Type::Signal)
                    .interface(COMPONENT)
                    .path(path)
                    .build()?;
                MessageStream::for_match_rule(rule, &connection, None).await
            })?
            .map_err(os)?;
        let actions = Arc::downgrade(&self.0.actions);
        // Not on a thread of the message bus, because an action may use it.
        let (send, presses) = std::sync::mpsc::channel::<(Action, Press)>();
        std::thread::Builder::new()
            .name("updraft-shortcuts".into())
            .spawn(move || presses.into_iter().for_each(|(action, press)| action(press)))
            .map_err(os)?;
        self.0.bus.spawn(async move {
            while let Some(Ok(signal)) = signals.next().await {
                let Some(actions) = actions.upgrade() else { return };
                let press = match signal.header().member().map(|m| m.as_str()) {
                    Some("globalShortcutPressed") => Press::Down,
                    Some("globalShortcutReleased") => Press::Up,
                    _ => continue,
                };
                let body = signal.body();
                let Ok((_, name, _)) = body.deserialize::<(String, String, i64)>() else {
                    continue;
                };
                let action = {
                    let actions = actions.lock().unwrap_or_else(PoisonError::into_inner);
                    actions.get(&name).cloned()
                };
                if let Some(action) = action
                    && send.send((action, press)).is_err()
                {
                    return;
                }
            }
        });
        *listening = true;
        Ok(())
    }
}

impl Inner {
    fn unregister(&self, name: &str) {
        let (connection, body) =
            (self.bus.session.clone(), (self.component.clone(), name.to_owned()));
        let done = self.bus.wait(CALL, async move {
            call::<_, bool>(&connection, SERVICE, "unregister", &body).await
        });
        if let Err(e) | Ok(Err(e)) = done.map(|r| r.map_err(os)) {
            tracing::warn!("a shortcut was not released: {e}");
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let names: Vec<String> = {
            let mut actions = self.actions.lock().unwrap_or_else(PoisonError::into_inner);
            actions.drain().map(|(name, _)| name).collect()
        };
        names.iter().for_each(|n| self.unregister(n));
    }
}
