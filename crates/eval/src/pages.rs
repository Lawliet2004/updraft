//! Serves the test pages on this computer only, and collects their state. The
//! checks of a task look at this state, not at what the agent says it did.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
};

use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

macro_rules! pages {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("../pages/", $name)))),*]
    };
}

const PAGES: &[(&str, &str)] = pages![
    "mail.html",
    "form.html",
    "shop.html",
    "sheet.html",
    "settings.html",
    "shapes.html",
    "article.html",
    "login.html",
    "slow.html",
    "todo.html",
    "files.html",
    "common.js",
    "common.css",
];

type States = Arc<Mutex<HashMap<String, Value>>>;

pub struct Pages {
    base: String,
    states: States,
    count: AtomicU32,
}

impl Pages {
    pub async fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        let states = States::default();
        let store = states.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let store = store.clone();
                tokio::spawn(async move {
                    if let Err(e) = answer(socket, &store).await {
                        tracing::debug!("a page request failed: {e}");
                    }
                });
            }
        });
        Ok(Self { base, states, count: AtomicU32::new(0) })
    }

    /// A number that was not used before, for the address of the next run.
    pub fn next(&self) -> u32 {
        self.count.fetch_add(1, Ordering::Relaxed)
    }

    /// Every run has its own address, so a late message from an old page cannot
    /// change the result of the next task.
    pub fn url(&self, run: &str, page: &str) -> String {
        format!("{}/{run}/{page}", self.base)
    }

    pub fn state(&self, run: &str) -> Value {
        let states = self.states.lock().unwrap_or_else(PoisonError::into_inner);
        states.get(run).cloned().unwrap_or(Value::Null)
    }
}

async fn answer(mut socket: TcpStream, states: &States) -> std::io::Result<()> {
    let mut data = Vec::new();
    let mut buffer = [0; 8192];
    let head_end = loop {
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        let n = socket.read(&mut buffer).await?;
        if n == 0 || data.len() > 1 << 16 {
            return Ok(());
        }
        data.extend_from_slice(&buffer[..n]);
    };
    let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
    let mut first = head.lines().next().unwrap_or_default().split(' ');
    let (method, path) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
    let mut parts = path.trim_start_matches('/').splitn(2, '/');
    let (run, name) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let name = name.split(['?', '#']).next().unwrap_or_default();
    if method == "POST" && name == "state" {
        let length = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse().ok()
            })
            .unwrap_or(0);
        while data.len() < head_end + length && length < 1 << 20 {
            let n = socket.read(&mut buffer).await?;
            if n == 0 {
                return Ok(());
            }
            data.extend_from_slice(&buffer[..n]);
        }
        if let Ok(state) = serde_json::from_slice::<Value>(&data[head_end..]) {
            let mut all = states.lock().unwrap_or_else(PoisonError::into_inner);
            let old = all.entry(run.to_owned()).or_default();
            // Messages can overtake each other.
            if old["n"].as_u64() < state["n"].as_u64() {
                *old = state;
            }
        }
        return socket.write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n").await;
    }
    let page = PAGES.iter().find(|(n, _)| *n == name);
    let (status, body) = page.map_or(("404 Not Found", ""), |(_, body)| ("200 OK", *body));
    let kind = match name.rsplit('.').next() {
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        _ => "text/html",
    };
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: {kind}; charset=utf-8\r\ncontent-length: {}\r\n\
         cache-control: no-store\r\nconnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(head.as_bytes()).await?;
    socket.write_all(body.as_bytes()).await
}
