//! Starts installed apps by the name that the start menu shows.

use std::{
    collections::HashMap,
    path::PathBuf,
    process::{Command, Stdio},
};

use updraft_platform::PlatformError;

use crate::bus::{Bus, os};

/// Nothing else can be started this way: no paths and no arguments.
pub(crate) fn app(_bus: &Bus, name: &str) -> Result<(), PlatformError> {
    let wanted = name.trim().to_lowercase();
    let best = installed()
        .into_iter()
        .filter_map(|(id, entry)| entry.score(&id, &wanted).map(|s| (s, id)))
        .min()
        .ok_or_else(|| PlatformError::NotFound(name.into()))?;
    // Follows the entry exactly, including the working folder and D-Bus start.
    run("gtk-launch", &best.1).or_else(|_| run("kstart", &format!("--application={}", best.1)))
}

pub(crate) fn url(url: &str) -> Result<(), PlatformError> {
    // Checked by the policy too. This keeps the function safe on its own.
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(PlatformError::Unsupported("only web addresses can be opened"));
    }
    run("xdg-open", url)
}

fn run(program: &str, argument: &str) -> Result<(), PlatformError> {
    let mut child = Command::new(program)
        .arg(argument)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(os)?;
    // Collects the helper when it ends, which is soon.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[derive(Default)]
struct Entry {
    names: Vec<String>,
    generic: Vec<String>,
}

impl Entry {
    /// Lower is better. `None` means it is a different app.
    fn score(&self, id: &str, wanted: &str) -> Option<u8> {
        if wanted.is_empty() {
            return None;
        }
        let last = id.rsplit('.').next().unwrap_or(id).to_lowercase();
        let is = |all: &[String]| all.iter().any(|n| n == wanted);
        if is(&self.names) || last == wanted {
            Some(0)
        } else if self.names.iter().any(|n| n.split_whitespace().any(|w| w == wanted)) {
            Some(1)
        } else if is(&self.generic) {
            Some(2)
        } else if self.generic.iter().any(|n| n.split_whitespace().any(|w| w == wanted)) {
            Some(3)
        } else {
            None
        }
    }
}

fn folders() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let shared = std::env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty());
    let shared = shared.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let all = home.into_iter().chain(std::env::split_paths(&shared).collect::<Vec<_>>());
    all.map(|p| p.join("applications")).collect()
}

/// By ID. The user's own entries come first and hide the shared ones.
fn installed() -> HashMap<String, Entry> {
    let mut all = HashMap::new();
    for folder in folders() {
        let Ok(files) = std::fs::read_dir(&folder) else { continue };
        for path in files.flatten().map(|f| f.path()) {
            let id = path.file_name().and_then(|n| n.to_str()?.strip_suffix(".desktop"));
            if let Some(id) = id
                && !all.contains_key(id)
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                all.insert(id.to_owned(), parse(&text));
            }
        }
    }
    all
}

/// Hidden entries stay in the list without a name, so that they still hide the
/// shared entry with the same ID.
fn parse(text: &str) -> Entry {
    let mut entry = Entry::default();
    let main = text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1);
    for line in main.take_while(|l| !l.starts_with('[')) {
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        // `Name[de]` is the name in another language.
        match key.split('[').next().unwrap_or(key) {
            "NoDisplay" | "Hidden" if value == "true" => return Entry::default(),
            "Type" if value != "Application" => return Entry::default(),
            "Name" => entry.names.push(value.to_lowercase()),
            "GenericName" => entry.generic.push(value.to_lowercase()),
            _ => {}
        }
    }
    entry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_apps_by_name_and_by_kind() {
        let kate = parse(
            "[Desktop Entry]\nType=Application\nName=Kate\nName[bn]=কেট\nGenericName=Text Editor\n\
             [Desktop Action New]\nName=New Window\n",
        );
        let score = |w: &str| kate.score("org.kde.kate", w);
        assert_eq!(score("kate"), Some(0));
        assert_eq!(score("কেট"), Some(0));
        assert_eq!(score("text editor"), Some(2));
        assert_eq!(score("editor"), Some(3));
        assert_eq!(score("new window"), None);
        let hidden = parse("[Desktop Entry]\nType=Application\nNoDisplay=true\nName=Secret\n");
        assert_eq!(hidden.score("x.y", "secret"), None);
    }

    #[test]
    fn only_web_addresses_are_opened() {
        for bad in ["file:///etc/passwd", "ls", "javascript:alert(1)"] {
            assert!(url(bad).is_err(), "{bad}");
        }
    }
}
