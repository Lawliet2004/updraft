/// Splits a byte stream into the `data` of server-sent events. Works on bytes,
/// so a character cut in half between two network reads is not damaged.
#[derive(Debug, Default)]
pub struct SseParser {
    line: Vec<u8>,
    data: Vec<u8>,
    has_data: bool,
    after_cr: bool,
}

impl SseParser {
    /// Feeds bytes and returns every event that is now complete.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        for &b in bytes {
            match b {
                // The second half of a CRLF pair.
                b'\n' if self.after_cr => self.after_cr = false,
                b'\r' | b'\n' => {
                    self.after_cr = b == b'\r';
                    self.end_line(&mut out);
                }
                _ => {
                    self.after_cr = false;
                    self.line.push(b);
                }
            }
        }
        out
    }

    fn end_line(&mut self, out: &mut Vec<String>) {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            if std::mem::take(&mut self.has_data) {
                let data = std::mem::take(&mut self.data);
                out.push(String::from_utf8_lossy(&data).into_owned());
            }
            return;
        }
        // The event name repeats the `type` field, so only `data` matters.
        if let Some(rest) = line.strip_prefix(b"data:") {
            if self.has_data {
                self.data.push(b'\n');
            }
            self.has_data = true;
            self.data.extend_from_slice(rest.strip_prefix(b" ").unwrap_or(rest));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_split_gives_the_same_events() {
        let text = "event: a\r\ndata: {\"x\":\"é🙂\"}\r\n\r\n: ping\n\ndata: one\ndata: two\n\ndata:[DONE]\n\n";
        let want = ["{\"x\":\"é🙂\"}", "one\ntwo", "[DONE]"];
        let bytes = text.as_bytes();
        for cut in 0..=bytes.len() {
            let mut p = SseParser::default();
            let mut got = p.push(&bytes[..cut]);
            got.extend(p.push(&bytes[cut..]));
            assert_eq!(got, want, "cut at {cut}");
        }
    }

    #[test]
    fn an_unfinished_event_is_not_delivered() {
        assert!(SseParser::default().push(b"data: {\"half\":").is_empty());
    }
}
