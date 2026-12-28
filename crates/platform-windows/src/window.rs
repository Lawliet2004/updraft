use std::path::Path;

use updraft_core::{Point, Rect};
use updraft_platform::{PlatformError, WindowInfo};
use windows::{
    Win32::{
        Foundation::{CloseHandle, E_ACCESSDENIED, HANDLE, HWND, LPARAM, POINT, RECT},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::{
            StationsAndDesktops::{
                CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, OpenInputDesktop,
            },
            Threading::{
                GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::WindowsAndMessaging::{
            EnumChildWindows, EnumWindows, GA_ROOT, GetAncestor, GetClassNameW,
            GetForegroundWindow, GetSystemMetrics, GetWindowRect, GetWindowTextW,
            GetWindowThreadProcessId, IsIconic, IsWindowVisible, SM_CXVIRTUALSCREEN,
            SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetForegroundWindow,
            WindowFromPoint,
        },
    },
    core::{BOOL, PWSTR},
};

use crate::os;

/// In physical pixels, because the process is per-monitor DPI aware.
pub(crate) fn virtual_screen() -> Rect {
    // SAFETY: no preconditions.
    unsafe {
        Rect::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

/// The window that has the focus. Fails for windows that a normal process must
/// not touch.
pub(crate) fn foreground() -> Result<WindowInfo, PlatformError> {
    if secure_desktop() {
        return Err(PlatformError::SecureDesktop);
    }
    // SAFETY: no preconditions.
    let window = unsafe { GetForegroundWindow() };
    if window.is_invalid() {
        return Err(PlatformError::NoWindow);
    }
    let info = describe(window);
    if !info.ours && is_elevated(process_of(window)) && !we_are_elevated() {
        return Err(PlatformError::Elevated { app: info.app });
    }
    Ok(info)
}

/// The window that has the focus, if it is not one of ours.
pub fn front() -> Option<u64> {
    // SAFETY: no preconditions.
    let window = unsafe { GetForegroundWindow() };
    // SAFETY: no preconditions.
    let ours = process_of(window) == unsafe { GetCurrentProcessId() };
    (!window.is_invalid() && !ours).then_some(window.0 as u64)
}

/// Gives the focus back to a window. Only works while we have it, which is
/// when it is needed.
pub fn focus(window: u64) -> bool {
    // SAFETY: a stale handle only makes this return false.
    unsafe { SetForegroundWindow(HWND(window as *mut _)) }.as_bool()
}

pub(crate) fn at(p: Point) -> Result<WindowInfo, PlatformError> {
    // SAFETY: no preconditions. Skips our click-through overlay, because
    // Windows does not hit-test transparent layered windows.
    let window = unsafe { GetAncestor(WindowFromPoint(POINT { x: p.x, y: p.y }), GA_ROOT) };
    if window.is_invalid() { Err(PlatformError::NoWindow) } else { Ok(describe(window)) }
}

/// Front first, which is the order Windows lists them in.
pub(crate) fn visible() -> Result<Vec<WindowInfo>, PlatformError> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the vector below, which outlives the call.
        let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
        list.push(window);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: `add` matches the pointer that is passed along.
    unsafe { EnumWindows(Some(add), LPARAM(&raw mut all as isize)) }.map_err(os)?;
    Ok(all
        .into_iter()
        .filter(|w| {
            // SAFETY: a stale handle only makes these return false.
            let shown = unsafe { IsWindowVisible(*w).as_bool() && !IsIconic(*w).as_bool() };
            shown && attribute::<u32>(*w, DWMWA_CLOAKED.0).unwrap_or(0) == 0
        })
        .map(describe)
        .filter(|w| !w.bounds.is_empty())
        .collect())
}

fn describe(window: HWND) -> WindowInfo {
    let mut title = [0u16; 512];
    // SAFETY: the buffer is valid, and its length is passed with it.
    let n = unsafe { GetWindowTextW(window, &mut title) };
    let title = String::from_utf16_lossy(&title[..usize::try_from(n).unwrap_or(0)]);
    let frame = attribute::<RECT>(window, DWMWA_EXTENDED_FRAME_BOUNDS.0).unwrap_or_else(|| {
        let mut r = RECT::default();
        // SAFETY: `r` is valid for writing. On failure it stays empty.
        let _ = unsafe { GetWindowRect(window, &mut r) };
        r
    });
    let mut pid = process_of(window);
    let mut app = exe_name(pid);
    if app == "applicationframehost.exe"
        && let Some(real) = store_app_process(window, pid)
    {
        pid = real;
        app = exe_name(pid);
    }
    WindowInfo {
        handle: window.0 as u64,
        title,
        app,
        bounds: from_rect(frame),
        // SAFETY: no preconditions.
        ours: pid == unsafe { GetCurrentProcessId() },
    }
}

pub(crate) fn from_rect(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

fn attribute<T: Default>(window: HWND, which: i32) -> Option<T> {
    let mut value = T::default();
    let size = u32::try_from(size_of::<T>()).ok()?;
    // SAFETY: `value` is valid for writing `size` bytes, and the callers pass
    // the type that Windows documents for each attribute.
    unsafe {
        DwmGetWindowAttribute(
            window,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(which),
            (&raw mut value).cast(),
            size,
        )
    }
    .ok()?;
    Some(value)
}

fn process_of(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: `pid` is valid for writing.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

/// Store apps are drawn inside a window of another process. The real process
/// owns one of the child windows.
fn store_app_process(window: HWND, host: u32) -> Option<u32> {
    unsafe extern "system" fn look(child: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the pair below, which outlives the call.
        let found = unsafe { &mut *(found.0 as *mut (u32, Option<u32>)) };
        let pid = process_of(child);
        if pid != 0 && pid != found.0 {
            found.1 = Some(pid);
            return false.into();
        }
        true.into()
    }
    let mut found = (host, None);
    // SAFETY: `look` matches the pointer that is passed along.
    let _ = unsafe { EnumChildWindows(Some(window), Some(look), LPARAM(&raw mut found as isize)) };
    found.1
}

/// Whether Chrome, or a program built on it, is in front.
pub(crate) fn is_chromium() -> bool {
    let mut name = [0u16; 64];
    // SAFETY: the buffer is ours, and an old window handle is only an error.
    let len = unsafe { GetClassNameW(GetForegroundWindow(), &mut name) };
    let len = usize::try_from(len).unwrap_or(0);
    String::from_utf16_lossy(&name[..len]).starts_with("Chrome_WidgetWin")
}

fn exe_name(pid: u32) -> String {
    let Ok(process) = Process::open(pid) else { return String::new() };
    let mut path = [0u16; 1024];
    let mut len = 1024;
    // SAFETY: the buffer and its length match, and the handle is open.
    let read = unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
    };
    if read.is_err() {
        return String::new();
    }
    let path = String::from_utf16_lossy(&path[..usize::try_from(len).unwrap_or(0)]);
    Path::new(&path).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

struct Process(HANDLE);

impl Process {
    fn open(pid: u32) -> windows::core::Result<Self> {
        // SAFETY: no preconditions.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map(Self)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: opened by `open` and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn is_elevated(pid: u32) -> bool {
    match Process::open(pid) {
        Ok(process) => token_is_elevated(process.0),
        // Not even its name may be read, so it has more rights than we do.
        Err(e) => e.code() == E_ACCESSDENIED,
    }
}

fn we_are_elevated() -> bool {
    // SAFETY: a pseudo handle that needs no closing.
    token_is_elevated(unsafe { GetCurrentProcess() })
}

fn token_is_elevated(process: HANDLE) -> bool {
    let mut token = HANDLE::default();
    // SAFETY: `token` is valid for writing.
    if let Err(e) = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } {
        return e.code() == E_ACCESSDENIED;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = u32::try_from(size_of::<TOKEN_ELEVATION>()).unwrap_or(0);
    // SAFETY: the buffer has the type and the size for `TokenElevation`, and
    // the token is closed once.
    let read = unsafe {
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size,
            &mut size,
        );
        let _ = CloseHandle(token);
        read
    };
    read.is_ok() && elevation.TokenIsElevated != 0
}

/// The lock screen and UAC prompts run on a desktop that we cannot open.
fn secure_desktop() -> bool {
    // SAFETY: no preconditions, and the handle is closed once.
    unsafe {
        match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) {
            Ok(desktop) => {
                let _ = CloseDesktop(desktop);
                false
            }
            Err(_) => true,
        }
    }
}
