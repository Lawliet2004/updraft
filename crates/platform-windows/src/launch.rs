use updraft_platform::PlatformError;
use windows::{
    Win32::{
        System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree,
            CoUninitialize,
        },
        UI::{
            Shell::{
                BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT,
                SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
                ShellExecuteW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, w},
};

use crate::os;

/// Starts an installed app by the name that the Start menu shows. Nothing else
/// can be started this way: no paths and no arguments.
pub(crate) fn app(name: &str) -> Result<(), PlatformError> {
    let _com = Com::new();
    let wanted = name.trim().to_lowercase();
    let apps = installed().map_err(os)?;
    let best = apps
        .iter()
        .filter_map(|(shown, id)| score(&shown.to_lowercase(), &wanted).map(|s| (s, shown, id)))
        .min_by_key(|(score, shown, _)| (*score, shown.len()))
        .ok_or_else(|| PlatformError::NotFound(name.into()))?;
    execute(&format!("shell:AppsFolder\\{}", best.2))
}

pub(crate) fn url(url: &str) -> Result<(), PlatformError> {
    // Checked by the policy too. This keeps the function safe on its own.
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(PlatformError::Unsupported("only web addresses can be opened"));
    }
    let _com = Com::new();
    execute(url)
}

/// Lower is better. `None` means it is a different app.
fn score(shown: &str, wanted: &str) -> Option<u8> {
    if wanted.is_empty() || (shown.contains("uninstall") && !wanted.contains("uninstall")) {
        return None;
    }
    if shown == wanted {
        Some(0)
    } else if shown.strip_prefix(wanted).is_some_and(|rest| rest.starts_with(' ')) {
        Some(1)
    } else if shown.split_whitespace().any(|word| word == wanted) || shown.ends_with(wanted) {
        Some(2)
    } else {
        None
    }
}

fn installed() -> windows::core::Result<Vec<(String, String)>> {
    let mut apps = Vec::new();
    // SAFETY: COM is ready on this thread. Every interface is released by its
    // own drop, before COM is shut down.
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut item = [None];
            // An error here only means the end of the list.
            if items.Next(&mut item, None).is_err() {
                break;
            }
            let [Some(item)] = item else { break };
            if let (Ok(shown), Ok(id)) =
                (name_of(&item, SIGDN_NORMALDISPLAY), name_of(&item, SIGDN_PARENTRELATIVEPARSING))
            {
                apps.push((shown, id));
            }
        }
    }
    Ok(apps)
}

fn name_of(item: &IShellItem, kind: SIGDN) -> windows::core::Result<String> {
    // SAFETY: the string is copied and then freed, as documented.
    unsafe {
        let text = item.GetDisplayName(kind)?;
        let copy = text.to_string();
        CoTaskMemFree(Some(text.0.cast()));
        Ok(copy?)
    }
}

fn execute(target: &str) -> Result<(), PlatformError> {
    // SAFETY: all strings live until the call returns.
    let code = unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL)
    };
    // Documented: anything above 32 is success.
    if code.0 as usize > 32 {
        Ok(())
    } else {
        Err(PlatformError::Os("Windows could not open it".into()))
    }
}

struct Com(bool);

impl Com {
    fn new() -> Self {
        // SAFETY: paired with `CoUninitialize` below, but only on success.
        let result =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self(result.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: `new` succeeded on this same thread.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_like_a_person_would() {
        assert!(score("notepad", "notepad") < score("notepad classic", "notepad"));
        assert_eq!(score("google chrome", "chrome"), Some(2));
        assert_eq!(score("uninstall chrome", "chrome"), None);
        assert_eq!(score("notepad++", "notepad"), None);
        assert_eq!(score("excel", "x"), None);
    }
}
