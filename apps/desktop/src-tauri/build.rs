/// Listing the commands here means that no window may call one unless a file in
/// `capabilities/` allows it.
const COMMANDS: &[&str] = &[
    "overview",
    "submit",
    "speech",
    "set_up_voice",
    "toggle_microphone",
    "microphones",
    "download_speech_model",
    "cancel_speech_download",
    "remove_speech_model",
    "stop",
    "resume",
    "decide",
    "dismiss",
    "focus_bar",
    "resize_bar",
    "drag_bar",
    "keep_bar_position",
    "open_settings",
    "save_settings",
    "sign_in",
    "cancel_sign_in",
    "sign_out",
    "save_key",
    "delete_key",
    "refresh_models",
    "history",
    "clear_history",
    "overlay_place",
    "remove_mark",
    "open_link",
    "quit",
];

fn main() {
    let manifest = tauri_build::AppManifest::new().commands(COMMANDS);
    let attributes = tauri_build::Attributes::new().app_manifest(manifest);
    if let Err(e) = tauri_build::try_build(attributes) {
        panic!("{e:#}");
    }
}
