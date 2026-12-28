//! The Updraft desktop app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod commands;
#[cfg(feature = "demo")]
mod demo;
mod history;
mod host;
mod links;
mod log;
mod marks;
#[cfg(target_os = "linux")]
mod panel;
mod service;
mod shell;
mod speech;

use std::{
    process::ExitCode,
    sync::{Arc, Mutex, PoisonError},
};

use tauri::{AppHandle, Emitter, Manager, RunEvent};
use tokio::sync::mpsc;
use updraft_auth::AuthManager;
use updraft_core::{StopSource, paths::data_dir};

use crate::{host::Host, marks::Remove, service::Service};

/// Shared by all commands.
pub struct App {
    service: Arc<Service>,
    shell: shell::Shell,
    remove_marks: mpsc::UnboundedSender<Remove>,
    speech: Arc<speech::Speech>,
    taken_shortcuts: Mutex<Vec<String>>,
}

impl App {
    fn taken_shortcuts(&self) -> Vec<String> {
        self.taken_shortcuts.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn set_taken_shortcuts(&self, taken: Vec<String>) {
        *self.taken_shortcuts.lock().unwrap_or_else(PoisonError::into_inner) = taken;
    }
}

fn main() -> ExitCode {
    log::start(data_dir().as_deref());

    let app = tauri::Builder::default()
        // Must be first: a second start only opens the bar of the first one.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            shell::open_settings(app);
            shell::open_bar(app);
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::overview,
            commands::submit,
            commands::speech,
            commands::set_up_voice,
            commands::toggle_microphone,
            commands::microphones,
            commands::download_speech_model,
            commands::cancel_speech_download,
            commands::remove_speech_model,
            commands::stop,
            commands::resume,
            commands::decide,
            commands::dismiss,
            commands::focus_bar,
            commands::resize_bar,
            commands::drag_bar,
            commands::keep_bar_position,
            commands::open_settings,
            commands::save_settings,
            commands::sign_in,
            commands::cancel_sign_in,
            commands::sign_out,
            commands::save_key,
            commands::delete_key,
            commands::refresh_models,
            commands::history,
            commands::clear_history,
            commands::overlay_place,
            commands::remove_mark,
            commands::open_link,
            commands::quit,
        ])
        .setup(|app| setup(app.handle()))
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            tracing::error!("Updraft could not start: {e}");
            return ExitCode::FAILURE;
        }
    };
    app.run(|app, event| match event {
        // The app stays in the background when the settings are closed.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::Exit => {
            let service = &app.state::<App>().service;
            service.stop(StopSource::Button);
            service.let_go();
        }
        _ => {}
    });
    ExitCode::SUCCESS
}

fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let dir = data_dir().ok_or("the folder for app data is not known")?;
    let auth = tauri::async_runtime::block_on(AuthManager::open(&dir))?;

    #[cfg(feature = "demo")]
    let service = {
        let service = Service::new(&dir, auth, Ok(Host::fake(&demo::desktop())));
        service.scripted(demo::model())
    };
    #[cfg(not(feature = "demo"))]
    let service = Service::new(&dir, auth, Host::new(&dir));
    let service = Arc::new(service);

    // If anything panics, nothing may stay pressed on the user's keyboard.
    let weak = Arc::downgrade(&service);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(service) = weak.upgrade() {
            service.let_go();
        }
        log::panicked(info);
        default_hook(info);
    }));

    let (remove_marks, removed) = mpsc::unbounded_channel();
    let (to, also) = (app.clone(), app.clone());
    let speech = speech::Speech::new(
        &dir,
        &service,
        move |state| {
            if let Err(e) = to.emit("speech", state) {
                tracing::warn!("the windows were not told about the microphone: {e}");
            }
        },
        move |text| {
            let app = also.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(problem) = commands::start(&app, &text).await
                    && let Err(e) = app.emit("refused", problem)
                {
                    tracing::warn!("the bar was not told about a problem: {e}");
                }
            });
        },
    );
    app.manage(App {
        service: service.clone(),
        shell: shell::Shell::default(),
        remove_marks,
        speech: speech.clone(),
        taken_shortcuts: Mutex::default(),
    });

    tauri::async_runtime::spawn(service.clone().keep_records());
    let to = app.clone();
    tauri::async_runtime::spawn(bridge::run(service.bus.subscribe(), move |events| {
        if let Err(e) = to.emit("events", events) {
            tracing::warn!("the windows did not get an event: {e}");
        }
    }));
    tauri::async_runtime::spawn(speech.clone().follow(service.bus.subscribe()));
    tauri::async_runtime::spawn(shell::make_room(app.clone(), service.bus.subscribe()));
    if let Ok(host) = &service.host {
        let to = app.clone();
        let (desktop, events) = (host.desktop.clone(), service.bus.subscribe());
        tauri::async_runtime::spawn(marks::follow(desktop, events, removed, move |marks| {
            shell::show_marks(&to, marks);
        }));
    }

    shell::create(app)?;
    speech.apply_settings();
    app.state::<App>().set_taken_shortcuts(shell::register_shortcuts(app));
    tray(app)?;

    let settings = service.settings();
    let first_start = !settings.privacy_accepted;
    if first_start || service.host.is_err() {
        shell::open_settings(app);
    } else {
        shell::show_bar(app);
    }
    // Lets the demo run by itself, for the smoke test.
    #[cfg(feature = "demo")]
    if let Ok(request) = std::env::var("UPDRAFT_DEMO_REQUEST") {
        let service = service.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            if let Err(e) = service.submit(&request).await {
                tracing::error!("demo: {}", e.text);
            }
        });
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = service.refresh_models().await {
            tracing::info!("the model list is not available yet: {}", e.text);
        }
        if let Err(e) = app.emit("changed", ()) {
            tracing::warn!("the windows were not told about the models: {e}");
        }
    });
    Ok(())
}

/// On Linux the tray needs a library that not every system has, and a missing
/// one would end the program. Starting the app again opens the bar as well.
#[cfg(target_os = "linux")]
fn has_tray() -> bool {
    ["libayatana-appindicator3.so.1", "libappindicator3.so.1"].iter().any(|name| {
        // SAFETY: a system library, which the tray loads in the same way.
        unsafe { libloading::Library::new(name) }.is_ok()
    })
}

fn tray(app: &AppHandle) -> tauri::Result<()> {
    #[cfg(target_os = "linux")]
    if !has_tray() {
        tracing::info!("no tray icon, because libayatana-appindicator3 is missing");
        return Ok(());
    }
    use tauri::{
        menu::{Menu, MenuItem},
        tray::TrayIconBuilder,
    };
    let item = |id, text| MenuItem::with_id(app, id, text, true, None::<&str>);
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "Open the bar")?,
            &item("settings", "Settings")?,
            &item("stop", "Stop the agent")?,
            &item("quit", "Quit Updraft")?,
        ],
    )?;
    let mut tray = TrayIconBuilder::new().menu(&menu).tooltip("Updraft").on_menu_event(
        |app, event| match event.id().as_ref() {
            "open" => shell::open_bar(app),
            "settings" => shell::open_settings(app),
            "stop" => app.state::<App>().service.stop(StopSource::Button),
            "quit" => app.exit(0),
            _ => {}
        },
    );
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}
