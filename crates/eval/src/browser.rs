//! A desktop with one window: a real, invisible Chrome. The agent sees its
//! accessibility tree and sends real mouse and keyboard events to it, but
//! nothing on the user's own screen is read or touched. For tests only.
//! It can also be an ordinary window, for tasks on the real screen.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, MutexGuard, PoisonError, mpsc as std_mpsc},
    time::{Duration, Instant},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use updraft_core::{Point, Rect};
use updraft_platform::{
    Button, Capture, CaptureArea, Desktop, Element, Frame, InputEvent, InputSink, Key,
    PlatformError, Role, UiTree, WindowInfo,
};

const WAIT: Duration = Duration::from_secs(10);
const SIZE: (i32, i32) = (1280, 800);

/// Counts everything that changes on a page, for `change_count`.
const COUNTER: &str = "(() => { let n = 0; const up = () => { n++; };
  window.__changes = () => performance.timeOrigin * 1000 + n;
  for (const e of ['input', 'change', 'scroll', 'focusin', 'focusout', 'load'])
    addEventListener(e, up, true);
  new MutationObserver(up).observe(document, { subtree: true, childList: true,
    attributes: true, characterData: true }); })()";

struct Call {
    method: &'static str,
    params: Value,
    reply: std_mpsc::Sender<Result<Value, String>>,
}

pub struct Browser {
    calls: mpsc::UnboundedSender<Call>,
    input: Mutex<Input>,
    _process: Process,
}

/// A running Chrome with its own empty profile. Both are gone after the drop.
struct Process {
    child: Child,
    profile: tempfile::TempDir,
    close: Option<mpsc::UnboundedSender<Call>>,
}

impl Process {
    fn start(arguments: &[&str]) -> Result<Self, PlatformError> {
        let chrome = find_chrome().ok_or_else(|| os("not found. Set UPDRAFT_CHROME"))?;
        let profile = tempfile::Builder::new().prefix("updraft-eval-").tempdir().map_err(os)?;
        let child = Command::new(chrome)
            .args(["--no-first-run", "--no-default-browser-check", "--disable-sync"])
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(os)?;
        Ok(Self { child, profile, close: None })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Asked first, because a killed Chrome leaves helpers that still write
        // into the profile while it is being deleted.
        let asked = self.close.as_ref().is_some_and(|calls| {
            let (reply, _) = std_mpsc::channel();
            calls.send(Call { method: "Browser.close", params: json!({}), reply }).is_ok()
        });
        let start = Instant::now();
        while asked && start.elapsed() < Duration::from_secs(3) {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Err(e) = self.child.kill().and_then(|()| self.child.wait()) {
            tracing::warn!("Chrome did not end: {e}");
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[derive(Default)]
struct Input {
    at: Point2,
    buttons: u32,
    held: Vec<Key>,
    last_press: Option<(Instant, Point2)>,
    clicks: u32,
}

#[derive(Default, Clone, Copy, PartialEq)]
struct Point2(i32, i32);

fn os(e: impl ToString) -> PlatformError {
    PlatformError::Os(format!("Chrome: {}", e.to_string()))
}

/// The usual places, or `UPDRAFT_CHROME`.
fn find_chrome() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("UPDRAFT_CHROME") {
        return Some(path.into());
    }
    let path = std::env::var_os("PATH")?;
    let names = ["google-chrome", "chromium", "chromium-browser", "chrome", "chrome.exe"];
    std::env::split_paths(&path)
        .flat_map(|dir| names.map(|n| dir.join(n)))
        .chain([
            r"C:\Program Files\Google\Chrome\Application\chrome.exe".into(),
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into(),
        ])
        .find(|p| p.is_file())
}

impl Browser {
    /// An invisible browser, or an ordinary window on the real screen. Of that
    /// one, only `show` and `page_size` are used.
    pub async fn start(visible: bool) -> Result<Self, PlatformError> {
        let mut process = Process::start(&[
            if visible { "--password-store=basic" } else { "--headless=new" },
            "--remote-debugging-port=0",
            "--disable-background-networking",
            "--hide-scrollbars",
            "--mute-audio",
            // No warning about these options above the page.
            "--test-type",
            // The agent may only see our own test pages.
            "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1",
            &format!("--window-size={},{}", SIZE.0, SIZE.1),
            "about:blank",
        ])?;
        let socket = page_socket(process.profile.path()).await?;
        let (socket, _) = tokio_tungstenite::connect_async(&socket).await.map_err(os)?;
        let (calls, mut wanted) = mpsc::unbounded_channel::<Call>();
        tokio::spawn(async move {
            let (mut to, mut from) = socket.split();
            let mut open = HashMap::new();
            let mut next = 0u64;
            loop {
                tokio::select! {
                    call = wanted.recv() => {
                        let Some(call) = call else { return };
                        next += 1;
                        let text = json!({"id": next, "method": call.method, "params": call.params});
                        open.insert(next, call.reply);
                        if to.send(Message::text(text.to_string())).await.is_err() {
                            return;
                        }
                    }
                    message = from.next() => {
                        let Some(Ok(message)) = message else { return };
                        let Ok(text) = message.to_text() else { continue };
                        let Ok(mut value) = serde_json::from_str::<Value>(text) else { continue };
                        // Everything without an ID is an event. None are needed.
                        let Some(reply) = value["id"].as_u64().and_then(|id| open.remove(&id))
                        else { continue };
                        let result = match value["error"]["message"].as_str() {
                            Some(e) => Err(e.to_owned()),
                            None => Ok(value["result"].take()),
                        };
                        let _ = reply.send(result);
                    }
                }
            }
        });
        process.close = Some(calls.clone());
        let browser = Self { calls, input: Mutex::default(), _process: process };
        tokio::task::block_in_place(|| {
            for method in ["Page.enable", "Accessibility.enable", "DOM.enable", "Runtime.enable"] {
                browser.call(method, json!({}))?;
            }
            browser.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": COUNTER}))?;
            if visible {
                return Ok(Value::Null);
            }
            browser.call(
                "Emulation.setDeviceMetricsOverride",
                json!({"width": SIZE.0, "height": SIZE.1, "deviceScaleFactor": 1, "mobile": false}),
            )
        })?;
        Ok(browser)
    }

    fn call(&self, method: &'static str, params: Value) -> Result<Value, PlatformError> {
        self.call_within(method, params, WAIT)
    }

    fn call_within(
        &self,
        method: &'static str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, PlatformError> {
        let (reply, answer) = std_mpsc::channel();
        self.calls.send(Call { method, params, reply }).map_err(|_| os("it has ended"))?;
        match answer.recv_timeout(limit) {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(e)) => Err(os(format!("{method}: {e}"))),
            Err(_) => Err(PlatformError::AppHung { app: "chrome.exe".into() }),
        }
    }

    fn evaluate(&self, code: &str) -> Result<Value, PlatformError> {
        let params = json!({"expression": code, "returnByValue": true});
        Ok(self.call("Runtime.evaluate", params)?["result"]["value"].take())
    }

    /// Opens a page and waits until it is loaded.
    pub fn show(&self, url: &str) -> Result<(), PlatformError> {
        *self.input() = Input::default();
        self.open_url(url)?;
        let start = Instant::now();
        let ready = format!(
            "location.href === {} && document.readyState === 'complete'",
            Value::String(url.into())
        );
        while start.elapsed() < WAIT {
            if self.evaluate(&ready).is_ok_and(|v| v == true) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(os(format!("{url} did not load")))
    }

    pub fn page_size(&self) -> Result<(f64, f64), PlatformError> {
        let sizes = self.evaluate("[innerWidth, innerHeight]")?;
        let at = |i: usize| sizes[i].as_f64().unwrap_or(1.0);
        Ok((at(0), at(1)))
    }

    fn input(&self) -> MutexGuard<'_, Input> {
        self.input.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn anything_held(&self) -> bool {
        let input = self.input();
        !input.held.is_empty() || input.buttons != 0
    }

    fn mouse(&self, kind: &str, at: Point2, more: Value) -> Result<(), PlatformError> {
        let mut params = json!({"type": kind, "x": at.0, "y": at.1});
        if let (Some(p), Value::Object(more)) = (params.as_object_mut(), more) {
            p.extend(more);
        }
        self.call("Input.dispatchMouseEvent", params).map(drop)
    }
}

/// Chrome writes its port into the profile when it is ready.
async fn page_socket(profile: &Path) -> Result<String, PlatformError> {
    let file = profile.join("DevToolsActivePort");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if let Ok(text) = std::fs::read_to_string(&file)
            && let Some(port) = text.lines().next()
            && let Ok(reply) = reqwest::get(format!("http://127.0.0.1:{port}/json/list")).await
            && let Ok(pages) = reply.json::<Vec<Value>>().await
            && let Some(page) = pages.iter().find(|p| p["type"] == "page")
            && let Some(socket) = page["webSocketDebuggerUrl"].as_str()
        {
            return Ok(socket.to_owned());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(os("it did not start"))
}

impl InputSink for Browser {
    fn send(&self, event: &InputEvent) -> Result<(), PlatformError> {
        let mut input = self.input();
        match event {
            InputEvent::Move(p) => {
                input.at = Point2(p.x, p.y);
                self.mouse("mouseMoved", input.at, json!({"buttons": input.buttons}))
            }
            InputEvent::Press(button) => {
                let (name, bit) = button_name(*button);
                let again = input.last_press.is_some_and(|(at, place)| {
                    at.elapsed() < Duration::from_millis(400) && place == input.at
                });
                input.clicks = if again { input.clicks + 1 } else { 1 };
                input.last_press = Some((Instant::now(), input.at));
                input.buttons |= bit;
                let more =
                    json!({"button": name, "buttons": input.buttons, "clickCount": input.clicks});
                self.mouse("mousePressed", input.at, more)
            }
            InputEvent::Release(button) => {
                let (name, bit) = button_name(*button);
                input.buttons &= !bit;
                let more =
                    json!({"button": name, "buttons": input.buttons, "clickCount": input.clicks});
                self.mouse("mouseReleased", input.at, more)
            }
            InputEvent::Scroll { dx, dy } => {
                let more = json!({"deltaX": dx * 100, "deltaY": -dy * 100});
                self.mouse("mouseWheel", input.at, more)
            }
            InputEvent::KeyDown(key) => {
                input.held.push(*key);
                self.key(true, *key, &input.held)
            }
            InputEvent::KeyUp(key) => {
                input.held.retain(|k| k != key);
                self.key(false, *key, &input.held)
            }
            InputEvent::Char(c) => {
                self.call("Input.insertText", json!({"text": c.to_string()})).map(drop)
            }
        }
    }
}

const fn button_name(button: Button) -> (&'static str, u32) {
    match button {
        Button::Left => ("left", 1),
        Button::Right => ("right", 2),
        Button::Middle => ("middle", 4),
    }
}

impl Browser {
    fn key(&self, down: bool, key: Key, held: &[Key]) -> Result<(), PlatformError> {
        let bit = |k, n| if held.contains(&k) { n } else { 0 };
        let modifiers =
            bit(Key::Alt, 1) | bit(Key::Ctrl, 2) | bit(Key::Meta, 4) | bit(Key::Shift, 8);
        let (name, code, number, text) = key_names(key);
        let mut params = json!({
            "type": if down { "rawKeyDown" } else { "keyUp" }, "modifiers": modifiers,
            "key": name, "code": code, "windowsVirtualKeyCode": number,
        });
        let plain = modifiers & !8 == 0;
        if down
            && plain
            && let Some(text) = text
        {
            params["type"] = json!("keyDown");
            params["text"] = json!(text);
        }
        if down && modifiers == 2 {
            // An invisible Chrome has no shortcuts of its own.
            let command = match key {
                Key::Char('a') => Some("selectAll"),
                Key::Char('z') => Some("undo"),
                Key::Char('c') => Some("copy"),
                Key::Char('x') => Some("cut"),
                Key::Char('v') => Some("paste"),
                _ => None,
            };
            if let Some(command) = command {
                params["commands"] = json!([command]);
            }
        }
        self.call("Input.dispatchKeyEvent", params).map(drop)
    }
}

/// Key, code, Windows key number, and the text it types.
fn key_names(key: Key) -> (String, String, u32, Option<String>) {
    let named = |name: &str, number: u32, text: Option<&str>| {
        (name.to_owned(), name.to_owned(), number, text.map(str::to_owned))
    };
    match key {
        Key::Ctrl => ("Control".into(), "ControlLeft".into(), 17, None),
        Key::Alt => ("Alt".into(), "AltLeft".into(), 18, None),
        Key::Shift => ("Shift".into(), "ShiftLeft".into(), 16, None),
        Key::Meta => ("Meta".into(), "MetaLeft".into(), 91, None),
        Key::Enter => named("Enter", 13, Some("\r")),
        Key::Tab => named("Tab", 9, None),
        Key::Escape => named("Escape", 27, None),
        Key::Space => (" ".into(), "Space".into(), 32, Some(" ".into())),
        Key::Backspace => named("Backspace", 8, None),
        Key::Delete => named("Delete", 46, None),
        Key::Insert => named("Insert", 45, None),
        Key::Home => named("Home", 36, None),
        Key::End => named("End", 35, None),
        Key::PageUp => named("PageUp", 33, None),
        Key::PageDown => named("PageDown", 34, None),
        Key::Up => named("ArrowUp", 38, None),
        Key::Down => named("ArrowDown", 40, None),
        Key::Left => named("ArrowLeft", 37, None),
        Key::Right => named("ArrowRight", 39, None),
        Key::F(n) => named(&format!("F{n}"), 111 + u32::from(n), None),
        Key::Char(c) => {
            let upper = c.to_ascii_uppercase();
            let code = if c.is_ascii_digit() { format!("Digit{c}") } else { format!("Key{upper}") };
            (c.to_string(), code, u32::from(upper), Some(c.to_string()))
        }
    }
}

impl Desktop for Browser {
    fn read_tree(&self, limit: Duration) -> Result<UiTree, PlatformError> {
        let start = Instant::now();
        let left = || limit.saturating_sub(start.elapsed()).max(Duration::from_millis(1));
        let window = self.active_window()?;
        let layout =
            self.call_within("DOMSnapshot.captureSnapshot", json!({"computedStyles": []}), left())?;
        let nodes = self.call_within("Accessibility.getFullAXTree", json!({}), left())?;
        let url = layout["documents"][0]["documentURL"]
            .as_u64()
            .and_then(|i| Some(layout["strings"][usize::try_from(i).ok()?].as_str()?.to_owned()));
        Ok(UiTree { elements: elements(&nodes, &layout), window, url, partial: false })
    }

    fn active_window(&self) -> Result<WindowInfo, PlatformError> {
        let title = self.evaluate("document.title")?;
        Ok(WindowInfo {
            handle: 1,
            title: title.as_str().unwrap_or_default().to_owned(),
            app: "chrome.exe".into(),
            bounds: Rect::new(0, 0, SIZE.0, SIZE.1),
            ours: false,
        })
    }

    fn visible_windows(&self) -> Result<Vec<WindowInfo>, PlatformError> {
        Ok(vec![self.active_window()?])
    }

    fn window_at(&self, point: Point) -> Result<WindowInfo, PlatformError> {
        let window = self.active_window()?;
        if window.bounds.contains(point) { Ok(window) } else { Err(PlatformError::NoWindow) }
    }

    fn change_count(&self) -> u64 {
        // While a page loads there is no counter, which is a change as well.
        self.evaluate("window.__changes?.()").ok().and_then(|v| v.as_f64()).unwrap_or(0.0) as u64
    }

    fn open_app(&self, name: &str) -> Result<(), PlatformError> {
        Err(PlatformError::NotFound(name.into()))
    }

    fn open_url(&self, url: &str) -> Result<(), PlatformError> {
        let result = self.call("Page.navigate", json!({"url": url}))?;
        match result["errorText"].as_str() {
            Some(e) => Err(os(e)),
            None => Ok(()),
        }
    }
}

impl Capture for Browser {
    fn capture(&self, area: CaptureArea) -> Result<Frame, PlatformError> {
        let screen = Rect::new(0, 0, SIZE.0, SIZE.1);
        let area = match area {
            CaptureArea::Region(r) => r,
            CaptureArea::ActiveWindow | CaptureArea::FullDesktop => screen,
        };
        let clip = json!({"x": area.x, "y": area.y, "width": area.w, "height": area.h, "scale": 1});
        let params = json!({"format": "jpeg", "quality": 95, "clip": clip});
        let reply = self.call("Page.captureScreenshot", params)?;
        let bytes =
            BASE64_STANDARD.decode(reply["data"].as_str().unwrap_or_default()).map_err(os)?;
        let picture = image::load_from_memory(&bytes).map_err(os)?.into_rgb8();
        Ok(Frame {
            area,
            width: picture.width(),
            height: picture.height(),
            rgb: picture.into_raw(),
        })
    }
}

/// Where each element is, and whether it is a password field.
fn places(layout: &Value) -> HashMap<u64, (Rect, bool)> {
    let doc = &layout["documents"][0];
    let number = |v: &Value| v.as_f64().unwrap_or(0.0);
    let (left, top) = (number(&doc["scrollOffsetX"]), number(&doc["scrollOffsetY"]));
    let ids = &doc["nodes"]["backendNodeId"];
    let indexes = doc["layout"]["nodeIndex"].as_array().into_iter().flatten();
    let bounds = doc["layout"]["bounds"].as_array().into_iter().flatten();
    let string = |i: &Value| {
        i.as_u64().and_then(|i| layout["strings"][usize::try_from(i).ok()?].as_str()).unwrap_or("")
    };
    let mut all = HashMap::new();
    for (index, b) in indexes.zip(bounds) {
        let Some(index) = index.as_u64().and_then(|i| usize::try_from(i).ok()) else { continue };
        let Some(id) = ids[index].as_u64() else { continue };
        let attributes = doc["nodes"]["attributes"][index].as_array();
        let password = attributes.is_some_and(|a| {
            a.chunks(2).any(|p| {
                string(&p[0]) == "type" && p.get(1).is_some_and(|v| string(v) == "password")
            })
        });
        let place = Rect::new(
            (number(&b[0]) - left).round() as i32,
            (number(&b[1]) - top).round() as i32,
            number(&b[2]).round() as i32,
            number(&b[3]).round() as i32,
        );
        all.entry(id).or_insert((place, password));
    }
    all
}

fn elements(nodes: &Value, layout: &Value) -> Vec<Element> {
    let places = places(layout);
    let nodes: Vec<&Value> = nodes["nodes"].as_array().into_iter().flatten().collect();
    let by_id: HashMap<&str, &Value> =
        nodes.iter().filter_map(|n| Some((n["nodeId"].as_str()?, *n))).collect();
    let name = |n: &Value| n["name"]["value"].as_str().unwrap_or_default().trim().to_owned();
    let mut all = Vec::new();
    for node in &nodes {
        if node["ignored"] == true {
            continue;
        }
        let Some(role) = node["role"]["value"].as_str().and_then(role) else { continue };
        let Some(id) = node["backendDOMNodeId"].as_u64() else { continue };
        let Some(&(bounds, password)) = places.get(&id) else { continue };
        if bounds.w <= 0 || bounds.h <= 0 {
            continue;
        }
        let name = name(node);
        if role == Role::Text {
            // The label of a button is part of the button already.
            let mut parent = node["parentId"].as_str().and_then(|p| by_id.get(p));
            let mut inside = false;
            while let Some(p) = parent {
                let r = p["role"]["value"].as_str().and_then(self::role);
                inside |= r.is_some_and(|r| r.is_interactive() && r != Role::Document);
                parent = p["parentId"].as_str().and_then(|p| by_id.get(p));
            }
            if inside {
                continue;
            }
        }
        let property = |wanted: &str| {
            let found = node["properties"].as_array()?.iter().find(|p| p["name"] == wanted)?;
            let value = &found["value"]["value"];
            Some(*value == true || *value == "true")
        };
        all.push(Element {
            key: format!("dom-{id}"),
            role,
            name,
            value: match &node["value"]["value"] {
                _ if password => None,
                Value::Null => role.is_editable().then(String::new),
                Value::String(s) => Some(s.clone()),
                other => Some(other.to_string()),
            },
            bounds,
            enabled: property("disabled") != Some(true),
            focused: property("focused") == Some(true) && role != Role::Document,
            selected: ["selected", "checked", "pressed"].iter().any(|p| property(p) == Some(true)),
            password,
        });
    }
    all
}

fn role(name: &str) -> Option<Role> {
    Some(match name {
        "button" | "DisclosureTriangle" => Role::Button,
        "link" => Role::Link,
        "textbox" | "searchbox" | "spinbutton" | "TextArea" => Role::Edit,
        "combobox" => Role::ComboBox,
        "checkbox" | "switch" => Role::CheckBox,
        "radio" => Role::RadioButton,
        "slider" => Role::Slider,
        "tab" => Role::Tab,
        "option" | "listitem" => Role::ListItem,
        "menuitem" | "menuitemcheckbox" => Role::MenuItem,
        "treeitem" => Role::TreeItem,
        "cell" | "gridcell" => Role::Cell,
        "heading" | "StaticText" => Role::Text,
        "image" | "img" | "Canvas" => Role::Image,
        "progressbar" => Role::Progress,
        "dialog" | "alert" | "alertdialog" => Role::Group,
        _ => return None,
    })
}
