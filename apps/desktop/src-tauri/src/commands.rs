//! What the pages may ask for. Which window may use which command is set in
//! `capabilities/`.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_opener::OpenerExt;
use updraft_auth::SignOut;
use updraft_core::{ApprovalId, Decision, StopSource, config::Settings};

use crate::{
    App,
    history::Entry,
    marks::Remove,
    service::{Overview, Problem},
    shell,
    speech::{SpeechModel, SpeechState},
};

type Reply<T> = Result<T, Problem>;

/// Tells every window to read the overview again.
fn changed(app: &AppHandle) {
    if let Err(e) = app.emit("changed", ()) {
        tracing::warn!("the windows were not told about a change: {e}");
    }
}

#[derive(Serialize)]
pub struct FullOverview {
    #[serde(flatten)]
    service: Overview,
    /// Shortcuts that another program already uses.
    taken_shortcuts: Vec<String>,
}

#[tauri::command]
pub async fn overview(app: State<'_, App>) -> Reply<FullOverview> {
    Ok(FullOverview {
        service: app.service.overview().await,
        taken_shortcuts: app.taken_shortcuts(),
    })
}

#[tauri::command]
pub async fn submit(handle: AppHandle, text: String) -> Reply<()> {
    start(&handle, &text).await
}

/// For typed and for spoken requests.
pub async fn start(handle: &AppHandle, text: &str) -> Reply<()> {
    if text.chars().count() > 8000 {
        return Err(Problem { code: "input", text: "That is too long.".into() });
    }
    if let Err(e) = shell::cover_monitors(handle) {
        tracing::warn!("the overlay could not be placed: {e}");
    }
    let app = handle.state::<App>();
    app.speech.hush();
    // Marks from an earlier answer are about an older screen.
    let _ = app.remove_marks.send(Remove::All);
    shell::give_focus_back(handle);
    let asks = !app.service.is_busy() && app.service.host.as_ref().is_ok_and(|h| h.will_ask());
    let tell = |asking: bool| {
        if asks && let Err(e) = handle.emit("asking", asking) {
            tracing::warn!("the bar was not told about the system's question: {e}");
        }
    };
    tell(true);
    let result = app.service.submit(text).await;
    tell(false);
    result
}

// ---- Voice ----------------------------------------------------------------

#[derive(Serialize)]
pub struct Speaking {
    state: SpeechState,
    model: Option<SpeechModel>,
}

#[tauri::command]
pub async fn speech(app: State<'_, App>) -> Reply<Speaking> {
    Ok(Speaking { state: app.speech.state(), model: app.speech.model() })
}

/// The microphone button before voice was ever used. The bar can turn on exactly
/// this, and only after a click that names the size of the download.
#[tauri::command]
pub async fn set_up_voice(handle: AppHandle, app: State<'_, App>) -> Reply<()> {
    let mut settings = app.service.settings();
    settings.voice.enabled = true;
    settings.voice.hands_free = true;
    settings.voice.spoken_replies = true;
    apply(&handle, &app, settings).await?;
    app.speech.download().await
}

/// The microphone button: starts listening, or mutes.
#[tauri::command]
pub async fn toggle_microphone(app: State<'_, App>) -> Reply<()> {
    app.speech.toggle();
    Ok(())
}

#[tauri::command]
pub async fn microphones() -> Reply<Vec<String>> {
    // Some sound systems take a while to answer.
    tokio::task::spawn_blocking(updraft_voice::mic::microphones)
        .await
        .map_err(|e| Problem { code: "speech", text: e.to_string() })
}

#[tauri::command]
pub async fn download_speech_model(app: State<'_, App>) -> Reply<()> {
    app.speech.download().await
}

#[tauri::command]
pub async fn cancel_speech_download(app: State<'_, App>) -> Reply<()> {
    app.speech.cancel_download();
    Ok(())
}

#[tauri::command]
pub async fn remove_speech_model(app: State<'_, App>) -> Reply<()> {
    app.speech.remove_model()
}

#[tauri::command]
pub fn stop(app: State<'_, App>) {
    app.speech.hush();
    app.service.stop(StopSource::Button);
}

#[tauri::command]
pub fn resume(handle: AppHandle, app: State<'_, App>) {
    shell::give_focus_back(&handle);
    app.service.resume();
}

#[tauri::command]
pub fn decide(handle: AppHandle, app: State<'_, App>, id: ApprovalId, decision: Decision) {
    shell::give_focus_back(&handle);
    app.service.decide(id, decision);
}

#[tauri::command]
pub fn dismiss(handle: AppHandle, app: State<'_, App>) {
    app.service.dismiss();
    app.speech.close();
    shell::hide_bar(&handle);
}

#[tauri::command]
pub fn focus_bar(handle: AppHandle) {
    shell::focus_bar(&handle);
}

#[tauri::command]
pub fn resize_bar(handle: AppHandle, height: f64) {
    shell::resize_bar(&handle, height);
}

/// Returns false if the page has to ask the desktop to move the window.
#[tauri::command]
pub fn drag_bar(handle: AppHandle, x: f64, y: f64) -> bool {
    shell::drag_bar(&handle, x, y)
}

/// Called after the user moved the bar.
#[tauri::command]
pub async fn keep_bar_position(handle: AppHandle, app: State<'_, App>) -> Reply<()> {
    shell::drop_bar(&handle);
    let mut settings = app.service.settings();
    settings.overlay.position = shell::bar_position(&handle);
    app.service.save_settings(settings).await
}

#[tauri::command]
pub fn open_settings(handle: AppHandle) {
    shell::open_settings(&handle);
}

#[tauri::command]
pub async fn save_settings(
    handle: AppHandle,
    app: State<'_, App>,
    settings: Settings,
) -> Reply<()> {
    apply(&handle, &app, settings).await
}

async fn apply(handle: &AppHandle, app: &App, settings: Settings) -> Reply<()> {
    let old = app.service.settings();
    app.service.save_settings(settings.clone()).await?;
    if old.voice != settings.voice || old.privacy_accepted != settings.privacy_accepted {
        let speech = app.speech.clone();
        // Waits for the old voice thread to end.
        let applied = tokio::task::spawn_blocking(move || speech.apply_settings()).await;
        if let Err(e) = applied {
            tracing::error!("voice settings: {e}");
        }
    }
    if old.shortcuts != settings.shortcuts || old.voice.enabled != settings.voice.enabled {
        app.set_taken_shortcuts(shell::register_shortcuts(handle));
    }
    changed(handle);
    Ok(())
}

/// Returns true if the plan notice has to be shown.
#[tauri::command]
pub async fn sign_in(handle: AppHandle, app: State<'_, App>, new_account: bool) -> Reply<bool> {
    let opener = handle.clone();
    let service = app.service.clone();
    let result = service
        .sign_in(new_account, move |url| {
            opener.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
        })
        .await;
    changed(&handle);
    if result.is_ok()
        && let Err(e) = service.refresh_models().await
    {
        tracing::warn!("the model list could not be read: {}", e.text);
    }
    changed(&handle);
    result
}

#[tauri::command]
pub fn cancel_sign_in(app: State<'_, App>) {
    app.service.cancel_sign_in();
}

#[tauri::command]
pub async fn sign_out(handle: AppHandle, app: State<'_, App>) -> Reply<SignOut> {
    let result = app.service.sign_out().await;
    changed(&handle);
    result
}

#[tauri::command]
pub async fn save_key(handle: AppHandle, app: State<'_, App>, key: String) -> Reply<()> {
    app.service.save_key(key).await?;
    changed(&handle);
    Ok(())
}

#[tauri::command]
pub async fn delete_key(handle: AppHandle, app: State<'_, App>) -> Reply<()> {
    app.service.delete_key().await?;
    changed(&handle);
    Ok(())
}

#[tauri::command]
pub async fn refresh_models(handle: AppHandle, app: State<'_, App>) -> Reply<()> {
    let result = app.service.refresh_models().await;
    changed(&handle);
    result
}

#[tauri::command]
pub fn history(app: State<'_, App>) -> Vec<Entry> {
    app.service.history.list()
}

#[tauri::command]
pub fn clear_history(app: State<'_, App>) -> Reply<()> {
    Ok(app.service.history.clear()?)
}

#[derive(Serialize)]
pub struct Place {
    x: i32,
    y: i32,
    scale: f64,
}

/// Where this overlay is, to turn desktop pixels into page pixels.
#[tauri::command]
pub fn overlay_place(window: WebviewWindow) -> Reply<Place> {
    let bad = |e: tauri::Error| Problem { code: "window", text: e.to_string() };
    let (x, y, scale) = shell::overlay_place(window.app_handle(), &window).map_err(bad)?;
    Ok(Place { x, y, scale })
}

#[tauri::command]
pub fn remove_mark(app: State<'_, App>, id: String) {
    let _ = app.remove_marks.send(Remove::One(id));
}

/// Pages can only name a link, never give an address.
#[tauri::command]
pub fn open_link(handle: AppHandle, link: crate::links::Link) -> Reply<()> {
    handle
        .opener()
        .open_url(link.url(), None::<&str>)
        .map_err(|e| Problem { code: "browser", text: e.to_string() })
}

#[tauri::command]
pub fn quit(handle: AppHandle) {
    handle.state::<App>().service.stop(StopSource::Button);
    handle.exit(0);
}
