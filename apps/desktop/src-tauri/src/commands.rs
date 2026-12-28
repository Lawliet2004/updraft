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
pub async fn submit(handle: AppHandle, app: State<'_, App>, text: String) -> Reply<()> {
    if text.chars().count() > 8000 {
        return Err(Problem { code: "input", text: "That is too long.".into() });
    }
    if let Err(e) = shell::cover_monitors(&handle) {
        tracing::warn!("the overlay could not be placed: {e}");
    }
    // Marks from an earlier answer are about an older screen.
    let _ = app.remove_marks.send(Remove::All);
    shell::give_focus_back(&handle);
    app.service.submit(&text).await
}

#[tauri::command]
pub fn stop(app: State<'_, App>) {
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

/// Called after the user moved the bar.
#[tauri::command]
pub async fn keep_bar_position(handle: AppHandle, app: State<'_, App>) -> Reply<()> {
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
    let old = app.service.settings();
    app.service.save_settings(settings.clone()).await?;
    if old.shortcuts != settings.shortcuts {
        app.set_taken_shortcuts(shell::register_shortcuts(&handle));
    }
    changed(&handle);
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
    let p = window.outer_position().map_err(bad)?;
    Ok(Place { x: p.x, y: p.y, scale: window.scale_factor().map_err(bad)? })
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
