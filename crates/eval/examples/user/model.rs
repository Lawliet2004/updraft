//! A model on this computer that answers from a script, for the real app. It
//! speaks the Responses API, as any server that a user can choose.

use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex, PoisonError},
    thread::sleep,
    time::Duration,
};

use serde_json::{Value, json};
use updraft_eval::script::{answer, find, latest_screen};

/// Also in `tools/linux-app-test.sh`.
const ADDRESS: &str = "127.0.0.1:48611";

/// Gets the newest snapshot and gives the arguments of one `act`, or of `finish`.
pub type Turn = Box<dyn FnOnce(&str) -> Value + Send>;

#[derive(Clone, Default)]
pub struct Model {
    turns: Arc<Mutex<VecDeque<Turn>>>,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl Model {
    pub fn start() -> Self {
        let model = Self::default();
        let listener = TcpListener::bind(ADDRESS).expect("the address of the model is in use");
        let shared = model.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let model = shared.clone();
                std::thread::spawn(move || {
                    if let Err(e) = model.serve(stream) {
                        println!("        the model lost a connection: {e}");
                    }
                });
            }
        });
        model
    }

    /// When the script has ended, the model says that it is done.
    pub fn play(&self, turns: Vec<Turn>) {
        *self.turns.lock().unwrap_or_else(PoisonError::into_inner) = turns.into();
        self.requests.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// The bodies of all requests since `play`.
    pub fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn serve(&self, stream: TcpStream) -> std::io::Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut to = stream;
        let (mut first, mut length) = (String::new(), 0);
        reader.read_line(&mut first)?;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? <= 2 {
                break;
            }
            if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        if !first.starts_with("POST") {
            let body = json!({"object": "list", "data": [{"id": "gpt-6-luna", "object": "model"}]});
            return write!(
                to,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{body}"
            );
        }
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        let screen = latest_screen(body["input"].as_array().map_or(&[], |a| &a[..]));
        let body_text = body["input"].to_string();
        let n = {
            let mut all = self.requests.lock().unwrap_or_else(PoisonError::into_inner);
            all.push(body);
            all.len()
        };
        let turn = self.turns.lock().unwrap_or_else(PoisonError::into_inner).pop_front();
        if std::env::var_os("UPDRAFT_SHOW_MODEL").is_some() {
            println!("        request {n}: {}", body_text);
        }
        let (tool, args) = match turn {
            Some(turn) => {
                let args = turn(&screen);
                (if args["summary"].is_string() { "finish" } else { "act" }, args)
            }
            None => (
                "finish",
                json!({"status": "done", "summary": "All done", "evidence": "I looked."}),
            ),
        };
        to.write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
        )?;
        if std::env::var_os("UPDRAFT_SHOW_MODEL").is_some() {
            println!("        answer: {tool} {args}");
        }
        for event in answer(n, tool, &args) {
            write!(to, "event: {}\ndata: {event}\n\n", event["type"].as_str().unwrap_or_default())?;
            to.flush()?;
            sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

/// The ID of an element, or one that does not exist, which fails later.
pub fn el(screen: &str, role: &str, name: &str) -> Value {
    json!({"el": find(screen, role, name, false).unwrap_or_else(|| "s0:0".into())})
}

pub fn act(actions: Value) -> Value {
    json!({"say": "Working on it", "actions": actions, "expect": {"kind": "none", "value": null}})
}
