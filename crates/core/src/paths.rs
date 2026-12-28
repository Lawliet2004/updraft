use std::path::PathBuf;

/// The folder for this app's own files, or `None` if the system does not say
/// where the user's home is. `UPDRAFT_DATA_DIR` overrides it.
pub fn data_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    if let Some(dir) = var("UPDRAFT_DATA_DIR") {
        return Some(dir);
    }
    if cfg!(windows) {
        var("LOCALAPPDATA").map(|p| p.join("Updraft"))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|p| p.join("Library/Application Support/Updraft"))
    } else {
        var("XDG_DATA_HOME")
            .or_else(|| var("HOME").map(|p| p.join(".local/share")))
            .map(|p| p.join("updraft"))
    }
}
