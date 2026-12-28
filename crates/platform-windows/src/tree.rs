//! Reads the accessibility tree through UI Automation. Calls go into other
//! programs and can hang, so they run on a worker thread that can be left
//! behind.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError, mpsc},
    time::Duration,
};

use updraft_platform::{Element, PlatformError, Role, UiTree, WindowInfo};
use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
            Ole::{SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound},
            Variant::{VARIANT, VT_ARRAY, VT_I4},
        },
        UI::Accessibility::{
            AutomationElementMode_None, CUIAutomation8, IUIAutomation2, IUIAutomationCacheRequest,
            IUIAutomationElement, TreeScope_Element, TreeScope_Subtree,
            UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID,
            UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId,
            UIA_DataItemControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
            UIA_GroupControlTypeId, UIA_HasKeyboardFocusPropertyId, UIA_HyperlinkControlTypeId,
            UIA_ImageControlTypeId, UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId,
            UIA_IsPasswordPropertyId, UIA_IsValuePatternAvailablePropertyId,
            UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId, UIA_NamePropertyId,
            UIA_PROPERTY_ID, UIA_PaneControlTypeId, UIA_ProgressBarControlTypeId,
            UIA_RadioButtonControlTypeId, UIA_RuntimeIdPropertyId,
            UIA_SelectionItemIsSelectedPropertyId, UIA_SliderControlTypeId,
            UIA_SplitButtonControlTypeId, UIA_TabItemControlTypeId, UIA_TextControlTypeId,
            UIA_TreeItemControlTypeId, UIA_ValueValuePropertyId, UIA_WindowControlTypeId,
        },
    },
    core::BSTR,
};

use crate::{os, window::from_rect};

/// More than this is a very large page. The rest is left out and marked.
const MAX_ELEMENTS: i32 = 3000;

type Answer = Result<UiTree, PlatformError>;
type Job = (WindowInfo, mpsc::Sender<Answer>);

pub(crate) struct TreeReader {
    worker: Mutex<Option<mpsc::Sender<Job>>>,
}

impl TreeReader {
    pub fn new() -> Self {
        Self { worker: Mutex::new(None) }
    }

    pub fn read(&self, window: WindowInfo, limit: Duration) -> Answer {
        let app = window.app.clone();
        // One read at a time. Waiting readers are bounded by their limits.
        let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        let (tx, rx) = mpsc::channel();
        let job = (window, tx);
        let failed = match &*worker {
            Some(w) => w.send(job).err().map(|e| e.0),
            None => Some(job),
        };
        if let Some(job) = failed {
            let new = start_worker()?;
            new.send(job).map_err(|_| PlatformError::Os("screen reading did not start".into()))?;
            *worker = Some(new);
        }
        match rx.recv_timeout(limit) {
            Ok(answer) => answer,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Leave the stuck thread behind. It ends by itself when the
                // app answers or closes, because nobody sends to it any more.
                *worker = None;
                Err(PlatformError::AppHung { app })
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                *worker = None;
                Err(PlatformError::Os("screen reading stopped".into()))
            }
        }
    }
}

fn start_worker() -> Result<mpsc::Sender<Job>, PlatformError> {
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("ui-automation".into())
        .spawn(move || {
            // SAFETY: the thread keeps COM until it ends. Windows cleans up.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let reader = Reader::new();
            for (window, answer) in rx {
                let result = match &reader {
                    Ok(reader) => reader.read(window).map_err(os),
                    Err(e) => Err(os(e.clone())),
                };
                // The caller may have given up already.
                let _ = answer.send(result);
            }
        })
        .map_err(|e| PlatformError::Os(e.to_string()))?;
    Ok(tx)
}

struct Reader {
    uia: IUIAutomation2,
    /// Everything except values.
    basics: IUIAutomationCacheRequest,
    /// Only the value and the key. Never used on password fields.
    values: IUIAutomationCacheRequest,
}

impl Reader {
    fn new() -> windows::core::Result<Self> {
        // SAFETY: COM is ready on this thread.
        unsafe {
            let uia: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            uia.SetConnectionTimeout(700)?;
            uia.SetTransactionTimeout(700)?;
            let request = |properties: &[UIA_PROPERTY_ID]| -> windows::core::Result<_> {
                let r = uia.CreateCacheRequest()?;
                for p in properties {
                    r.AddProperty(*p)?;
                }
                r.SetTreeScope(TreeScope_Element)?;
                // No live connection to each element, which is much faster.
                r.SetAutomationElementMode(AutomationElementMode_None)?;
                Ok(r)
            };
            let basics = request(&[
                UIA_RuntimeIdPropertyId,
                UIA_NamePropertyId,
                UIA_ControlTypePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_SelectionItemIsSelectedPropertyId,
            ])?;
            let values = request(&[UIA_RuntimeIdPropertyId, UIA_ValueValuePropertyId])?;
            Ok(Self { uia, basics, values })
        }
    }

    fn read(&self, window: WindowInfo) -> windows::core::Result<UiTree> {
        // SAFETY: plain COM calls on interfaces that this thread owns.
        unsafe {
            let root = self.uia.ElementFromHandle(HWND(window.handle as *mut _))?;
            let is = |property, value: bool| {
                self.uia.CreatePropertyCondition(property, &VARIANT::from(value))
            };
            let on_screen = is(UIA_IsOffscreenPropertyId, false)?;
            let shown =
                self.uia.CreateAndCondition(&self.uia.ControlViewCondition()?, &on_screen)?;
            // The condition is evaluated in the other program, so the value of
            // a password field is never even asked for.
            let readable = self.uia.CreateAndCondition(
                &is(UIA_IsValuePatternAvailablePropertyId, true)?,
                &is(UIA_IsPasswordPropertyId, false)?,
            )?;
            let readable = self.uia.CreateAndCondition(&shown, &readable)?;

            let found = root.FindAllBuildCache(TreeScope_Subtree, &shown, &self.basics)?;
            let total = found.Length()?;
            let mut elements = Vec::new();
            for i in 0..total.min(MAX_ELEMENTS) {
                // An element can vanish while we read. Leave it out.
                if let Ok(e) = found.GetElement(i).and_then(|e| convert(&e, i)) {
                    elements.push(e);
                }
            }
            let mut values = HashMap::new();
            let found = root.FindAllBuildCache(TreeScope_Subtree, &readable, &self.values)?;
            for i in 0..found.Length()?.min(MAX_ELEMENTS) {
                if let Ok(e) = found.GetElement(i)
                    && let Some(key) = runtime_id(&e)
                    && let Ok(value) = e.GetCachedPropertyValue(UIA_ValueValuePropertyId)
                {
                    values.insert(key, text(&BSTR::try_from(&value).unwrap_or_default()));
                }
            }
            for e in elements.iter_mut().filter(|e| !e.password) {
                e.value = values.remove(&e.key).filter(|v| e.role.is_editable() || !v.is_empty());
            }
            // In browsers the value of the page itself is its address.
            let url = elements
                .iter_mut()
                .filter(|e| e.role == Role::Document)
                .find_map(|e| e.value.take_if(|v| is_address(v)));
            Ok(UiTree { window, elements, url, partial: total > MAX_ELEMENTS })
        }
    }
}

/// Apps can put anything into their texts, even broken UTF-16.
fn text(s: &BSTR) -> String {
    String::from_utf16_lossy(s)
}

fn is_address(v: &str) -> bool {
    ["http://", "https://", "file://", "about:", "chrome://", "edge://"]
        .iter()
        .any(|p| v.starts_with(p))
}

fn convert(e: &IUIAutomationElement, index: i32) -> windows::core::Result<Element> {
    // SAFETY: only reads the cache that was filled by the search.
    unsafe {
        let selected = e
            .GetCachedPropertyValue(UIA_SelectionItemIsSelectedPropertyId)
            .ok()
            .and_then(|v| bool::try_from(&v).ok())
            .unwrap_or(false);
        Ok(Element {
            key: runtime_id(e).unwrap_or_else(|| format!("#{index}")),
            role: role(e.CachedControlType()?),
            name: text(&e.CachedName()?),
            value: None,
            bounds: from_rect(e.CachedBoundingRectangle()?),
            enabled: e.CachedIsEnabled()?.as_bool(),
            focused: e.CachedHasKeyboardFocus()?.as_bool(),
            selected,
            password: e.CachedIsPassword()?.as_bool(),
        })
    }
}

/// UI Automation's own identity for an element, as text.
fn runtime_id(e: &IUIAutomationElement) -> Option<String> {
    // SAFETY: the array is only read, within its own bounds, while the
    // `VARIANT` that owns it is alive.
    unsafe {
        let v = e.GetCachedPropertyValue(UIA_RuntimeIdPropertyId).ok()?;
        let raw = &v.Anonymous.Anonymous;
        if raw.vt.0 != VT_ARRAY.0 | VT_I4.0 {
            return None;
        }
        let array = raw.Anonymous.parray;
        if array.is_null() {
            return None;
        }
        let (low, high) = (SafeArrayGetLBound(array, 1).ok()?, SafeArrayGetUBound(array, 1).ok()?);
        let mut parts = Vec::new();
        for i in low..=high {
            let mut part = 0i32;
            SafeArrayGetElement(array, &i, (&raw mut part).cast()).ok()?;
            parts.push(format!("{part:x}"));
        }
        (!parts.is_empty()).then(|| parts.join("."))
    }
}

fn role(t: UIA_CONTROLTYPE_ID) -> Role {
    [
        (UIA_ButtonControlTypeId, Role::Button),
        (UIA_SplitButtonControlTypeId, Role::Button),
        (UIA_CheckBoxControlTypeId, Role::CheckBox),
        (UIA_ComboBoxControlTypeId, Role::ComboBox),
        (UIA_EditControlTypeId, Role::Edit),
        (UIA_DocumentControlTypeId, Role::Document),
        (UIA_HyperlinkControlTypeId, Role::Link),
        (UIA_ListItemControlTypeId, Role::ListItem),
        (UIA_MenuItemControlTypeId, Role::MenuItem),
        (UIA_RadioButtonControlTypeId, Role::RadioButton),
        (UIA_SliderControlTypeId, Role::Slider),
        (UIA_TabItemControlTypeId, Role::Tab),
        (UIA_TreeItemControlTypeId, Role::TreeItem),
        (UIA_DataItemControlTypeId, Role::Cell),
        (UIA_ImageControlTypeId, Role::Image),
        (UIA_TextControlTypeId, Role::Text),
        (UIA_ProgressBarControlTypeId, Role::Progress),
        (UIA_GroupControlTypeId, Role::Group),
        (UIA_PaneControlTypeId, Role::Group),
        (UIA_WindowControlTypeId, Role::Group),
    ]
    .into_iter()
    .find(|(id, _)| *id == t)
    .map_or(Role::Other, |(_, role)| role)
}
