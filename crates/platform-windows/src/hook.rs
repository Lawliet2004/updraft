//! Watches for real user input and for changes in any window. Both need a
//! thread with a message loop. They have one each, so that a flood of window
//! events can never delay the stop key.

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread::JoinHandle,
};

use updraft_core::Point;
use updraft_platform::{Chord, PlatformError, RawInput, RawKind, Signal, UserDetector};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::Threading::{
        GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
    },
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{
            CallNextHookEx, EVENT_OBJECT_CREATE, EVENT_OBJECT_TEXTSELECTIONCHANGED,
            EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, GetMessageW, HHOOK, KBDLLHOOKSTRUCT,
            LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PostThreadMessageW, SetTimer,
            SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
            WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_KEYDOWN, WM_LBUTTONDOWN,
            WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN,
            WM_SYSKEYDOWN, WM_TIMER, WM_XBUTTONDOWN,
        },
    },
};

use crate::{
    input::{TAG, from_virtual_key},
    os,
};

/// Windows silently drops a hook that was once too slow, so set it again.
const REFRESH_MS: u32 = 30_000;

struct Watch {
    detector: UserDetector,
    on_signal: Box<dyn Fn(Signal)>,
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Calls back on the hook thread, so the callback must be quick.
pub struct InputWatcher(LoopThread);

impl InputWatcher {
    pub fn start(
        stop: Chord,
        on_signal: impl Fn(Signal) + Send + 'static,
    ) -> Result<Self, PlatformError> {
        LoopThread::start("input-hook", move |ready| {
            // SAFETY: the handle is the calling thread's own.
            if let Err(e) =
                unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) }
            {
                tracing::warn!("the input hook runs at normal priority: {e}");
            }
            let watch = Watch { detector: UserDetector::new(stop), on_signal: Box::new(on_signal) };
            WATCH.with(|w| *w.borrow_mut() = Some(watch));
            let mut hooks = match Hooks::set() {
                Ok(hooks) => hooks,
                Err(e) => return ready(Err(os(e))),
            };
            // SAFETY: a timer without a window posts to this thread.
            unsafe { SetTimer(None, 0, REFRESH_MS, None) };
            ready(Ok(()));
            run_messages(|message| {
                if message == WM_TIMER {
                    match Hooks::set() {
                        Ok(new) => hooks = new,
                        Err(e) => tracing::warn!("could not renew the input hook: {e}"),
                    }
                }
            });
            drop(hooks);
        })
        .map(Self)
    }

    pub fn is_running(&self) -> bool {
        self.0.is_running()
    }
}

struct Hooks([HHOOK; 2]);

impl Hooks {
    fn set() -> windows::core::Result<Self> {
        // SAFETY: both callbacks have the required signature and live forever.
        unsafe {
            let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0)?;
            match SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0) {
                Ok(mouse) => Ok(Self([keys, mouse])),
                Err(e) => {
                    let _ = UnhookWindowsHookEx(keys);
                    Err(e)
                }
            }
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for hook in self.0 {
            // SAFETY: set by `set` on this thread. Windows may already have
            // removed it, which is the reason for the renewal.
            let _ = unsafe { UnhookWindowsHookEx(hook) };
        }
    }
}

fn report(input: RawInput) {
    WATCH.with(|w| {
        // Never fails: hooks are not called while another one is running here.
        if let Ok(mut watch) = w.try_borrow_mut()
            && let Some(watch) = watch.as_mut()
            && let Some(signal) = watch.detector.push(input)
        {
            (watch.on_signal)(signal);
        }
    });
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for this hook Windows passes a valid `KBDLLHOOKSTRUCT`.
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(u32::try_from(wparam.0), Ok(WM_KEYDOWN | WM_SYSKEYDOWN));
        let key = from_virtual_key(k.vkCode);
        report(RawInput {
            kind: if down { RawKind::KeyDown(key) } else { RawKind::KeyUp(key) },
            at_ms: u64::from(k.time),
            ours: k.flags.contains(LLKHF_INJECTED) && k.dwExtraInfo == TAG,
        });
    }
    // SAFETY: passes on exactly what was received. The user's keys always
    // reach the app they were meant for.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for this hook Windows passes a valid `MSLLHOOKSTRUCT`.
        let m = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let kind = match u32::try_from(wparam.0).unwrap_or(0) {
            WM_MOUSEMOVE => Some(RawKind::MouseMove(Point::new(m.pt.x, m.pt.y))),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL => Some(RawKind::MouseAction),
            _ => None,
        };
        if let Some(kind) = kind {
            report(RawInput {
                kind,
                at_ms: u64::from(m.time),
                ours: m.flags & LLMHF_INJECTED != 0 && m.dwExtraInfo == TAG,
            });
        }
    }
    // SAFETY: as in `on_key`.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

static CHANGES: AtomicU64 = AtomicU64::new(0);

/// Counts window and control changes in all other programs.
pub(crate) struct ChangeCounter {
    _thread: LoopThread,
}

impl ChangeCounter {
    pub fn start() -> Result<Self, PlatformError> {
        let thread = LoopThread::start("window-events", |ready| {
            let watch = |from, to| {
                // SAFETY: the callback has the required signature, and out of
                // context events arrive through this thread's message loop.
                unsafe {
                    SetWinEventHook(
                        from,
                        to,
                        None,
                        Some(on_change),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                }
            };
            let hooks = [
                watch(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND),
                watch(EVENT_OBJECT_CREATE, EVENT_OBJECT_TEXTSELECTIONCHANGED),
            ];
            if hooks.iter().any(HWINEVENTHOOK::is_invalid) {
                return ready(Err(PlatformError::Os("could not watch window events".into())));
            }
            ready(Ok(()));
            run_messages(|_| {});
            for hook in hooks {
                // SAFETY: set above, on this thread.
                let _ = unsafe { UnhookWinEvent(hook) };
            }
        })?;
        Ok(Self { _thread: thread })
    }

    #[expect(clippy::unused_self, reason = "proves that the thread was started")]
    pub fn get(&self) -> u64 {
        CHANGES.load(Relaxed)
    }
}

unsafe extern "system" fn on_change(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // The mouse pointer and the text cursor blink and move all the time.
    const POINTER: i32 = -9;
    const CARET: i32 = -8;
    if object != POINTER && object != CARET {
        CHANGES.fetch_add(1, Relaxed);
    }
}

/// A thread that runs a message loop until this value is dropped.
struct LoopThread {
    id: u32,
    handle: Option<JoinHandle<()>>,
}

type Ready<'a> = &'a dyn Fn(Result<(), PlatformError>);

impl LoopThread {
    fn start(
        name: &str,
        body: impl FnOnce(Ready<'_>) + Send + 'static,
    ) -> Result<Self, PlatformError> {
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                // SAFETY: no preconditions.
                let id = unsafe { GetCurrentThreadId() };
                body(&|result| {
                    // The starter waits for exactly this message.
                    let _ = tx.send(result.map(|()| id));
                });
            })
            .map_err(|e| PlatformError::Os(e.to_string()))?;
        let id = rx
            .recv()
            .map_err(|_| PlatformError::Os(format!("the {name} thread did not start")))??;
        Ok(Self { id, handle: Some(handle) })
    }

    fn is_running(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_finished())
    }
}

impl Drop for LoopThread {
    fn drop(&mut self) {
        // SAFETY: at worst the thread is already gone and this fails.
        let posted = unsafe { PostThreadMessageW(self.id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if posted.is_ok()
            && let Some(handle) = self.handle.take()
        {
            let _ = handle.join();
        }
    }
}

fn run_messages(mut on: impl FnMut(u32)) {
    let mut message = MSG::default();
    // SAFETY: `message` is valid for writing. 0 is WM_QUIT and -1 an error.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        on(message.message);
    }
}
