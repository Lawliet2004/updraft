//! Reads the arguments of `act` while they are still being written, so that the
//! first action can run before the model has finished the last one.

use serde_json::Value;

use crate::action::{Action, Condition};

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Say(String),
    /// Position in `actions`, and the action or why it made no sense.
    Action(u32, Result<Action, String>),
    Expect(Condition),
}

/// Finds where values start and end by counting brackets outside of strings.
/// The values themselves are parsed by `serde_json`.
#[derive(Debug, Default)]
pub struct ActParser {
    buf: Vec<u8>,
    /// Bytes of `buf` already looked at.
    pos: usize,
    depth: u32,
    in_string: bool,
    escaped: bool,
    /// Start of the string that is open, or of the last one that closed.
    string_start: usize,
    /// The last string that closed at the top level. A `:` turns it into a key.
    last_string: Option<(usize, usize)>,
    key: String,
    after_colon: bool,
    value_start: Option<usize>,
    next_index: u32,
}

impl ActParser {
    pub fn push(&mut self, delta: &str) -> Vec<Item> {
        self.buf.extend_from_slice(delta.as_bytes());
        let mut out = Vec::new();
        while self.pos < self.buf.len() {
            let (i, b) = (self.pos, self.buf[self.pos]);
            self.pos += 1;
            if self.in_string {
                match b {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'"' => {
                        self.in_string = false;
                        if self.depth == 1 {
                            self.string_closed(i, &mut out);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match b {
                b'"' => {
                    self.in_string = true;
                    self.string_start = i;
                }
                b':' if self.depth == 1 => {
                    if let Some((a, z)) = self.last_string.take() {
                        self.key = serde_json::from_slice(&self.buf[a..=z]).unwrap_or_default();
                    }
                    self.after_colon = true;
                }
                b',' if self.depth == 1 => self.after_colon = false,
                b'{' | b'[' => {
                    self.depth += 1;
                    let entry = self.depth == 3 && self.key == "actions";
                    let expect = self.depth == 2 && self.key == "expect" && self.after_colon;
                    if b == b'{' && (entry || expect) {
                        self.value_start = Some(i);
                    }
                }
                b'}' | b']' => {
                    self.object_closed(i, &mut out);
                    self.depth = self.depth.saturating_sub(1);
                }
                _ => {}
            }
        }
        out
    }

    /// Everything received so far, for comparing with the final arguments.
    pub fn text(&self) -> &[u8] {
        &self.buf
    }

    fn string_closed(&mut self, end: usize, out: &mut Vec<Item>) {
        let range = (self.string_start, end);
        if !self.after_colon {
            self.last_string = Some(range);
        } else if self.key == "say"
            && let Ok(text) = serde_json::from_slice(&self.buf[range.0..=range.1])
        {
            out.push(Item::Say(text));
        }
    }

    fn object_closed(&mut self, end: usize, out: &mut Vec<Item>) {
        let entry = self.depth == 3 && self.key == "actions";
        let expect = self.depth == 2 && self.key == "expect";
        if !entry && !expect {
            return;
        }
        let Some(start) = self.value_start.take() else { return };
        let bytes = &self.buf[start..=end];
        if entry {
            let index = self.next_index;
            self.next_index += 1;
            // Through `Value` first: it reports a repeated `op` the same way a
            // full parse would.
            let action = serde_json::from_slice::<Value>(bytes)
                .and_then(serde_json::from_value)
                .map_err(|e| e.to_string());
            out.push(Item::Action(index, action));
        } else if let Ok(condition) = serde_json::from_slice(bytes) {
            out.push(Item::Expect(condition));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARGS: &str = r#"{ "say" : "Écris \"a}]\" 🙂", "actions": [
        {"op":"click","target":{"el":"s4:3"},"button":"left","count":1},
        {"op":"type","target":null,"text":"brace } bracket ] quote \" slash \\","replace":false},
        {"op":"fly","target":null},
        {"op":"wait","for":{"kind":"none","value":null},"timeout_ms":5}
      ], "expect":{"kind":"element_appears","value":"actions"} }"#;

    fn check(items: &[Item]) {
        assert_eq!(items.len(), 6, "{items:?}");
        assert_eq!(items[0], Item::Say("Écris \"a}]\" 🙂".into()));
        assert!(matches!(&items[1], Item::Action(0, Ok(Action::Click { count: 1, .. }))));
        assert!(matches!(&items[2], Item::Action(1, Ok(Action::Type { text, .. }))
            if text == "brace } bracket ] quote \" slash \\"));
        assert!(matches!(&items[3], Item::Action(2, Err(_))));
        assert!(matches!(&items[4], Item::Action(3, Ok(Action::Wait { .. }))));
        assert!(matches!(&items[5], Item::Expect(c) if c.value.as_deref() == Some("actions")));
    }

    #[test]
    fn every_split_gives_the_same_items() {
        for (cut, _) in ARGS.char_indices() {
            let mut p = ActParser::default();
            let mut items = p.push(&ARGS[..cut]);
            items.extend(p.push(&ARGS[cut..]));
            check(&items);
        }
        let mut p = ActParser::default();
        let items: Vec<_> = ARGS.chars().flat_map(|c| p.push(c.encode_utf8(&mut [0; 4]))).collect();
        check(&items);
    }

    #[test]
    fn an_action_is_ready_the_moment_it_closes() {
        let end = ARGS.find("\"count\":1}").unwrap() + "\"count\":1}".len();
        let mut p = ActParser::default();
        assert_eq!(p.push(&ARGS[..end - 1]).len(), 1, "only the say so far");
        assert_eq!(p.push(&ARGS[end - 1..end]).len(), 1);
    }

    #[test]
    fn extra_fields_and_bad_ids_are_errors() {
        for bad in [
            r#"{"op":"key","keys":"a","sudo":true}"#,
            r#"{"op":"hover","target":{"el":"41:3"}}"#,
            r#"{"op":"hover","target":{"el":"s4:3","x":1}}"#,
            r#"{"op":"click","target":{"el":"s4:3"},"button":"left"}"#,
        ] {
            let items = ActParser::default().push(&format!("{{\"actions\":[{bad}"));
            assert!(matches!(&items[..], [Item::Action(0, Err(_))]), "{bad}: {items:?}");
        }
    }
}
