//! Reads server-sent events from a byte stream, as much of the format as the
//! Messages API uses: `event:` and `data:` fields, comments, blank-line framing.

use std::io::{self, BufRead};

#[derive(Debug, PartialEq)]
pub struct Event {
    /// The `event:` field, or "message" when the server sent none.
    pub name: String,
    pub data: String,
}

pub struct Reader<R> {
    inner: R,
    line: String,
}

impl<R: BufRead> Reader<R> {
    pub fn new(inner: R) -> Self {
        Reader {
            inner,
            line: String::new(),
        }
    }
}

impl<R: BufRead> Iterator for Reader<R> {
    type Item = io::Result<Event>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut name = String::new();
        let mut data: Option<String> = None;
        loop {
            self.line.clear();
            match self.inner.read_line(&mut self.line) {
                Ok(0) => {
                    // The stream ended without a final blank line; keep the last event anyway.
                    return data.map(|data| Ok(finish(name, data)));
                }
                Ok(_) => {}
                Err(err) => return Some(Err(err)),
            }
            let line = self.line.strip_suffix('\n').unwrap_or(&self.line);
            let line = line.strip_suffix('\r').unwrap_or(line);

            if line.is_empty() {
                if let Some(data) = data {
                    return Some(Ok(finish(name, data)));
                }
                name.clear();
                continue;
            }
            if line.starts_with(':') {
                continue;
            }
            let (field, value) = match line.split_once(':') {
                Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
                None => (line, ""),
            };
            match field {
                "event" => name = value.to_string(),
                "data" => match &mut data {
                    Some(data) => {
                        data.push('\n');
                        data.push_str(value);
                    }
                    None => data = Some(value.to_string()),
                },
                _ => {}
            }
        }
    }
}

fn finish(name: String, data: String) -> Event {
    let name = if name.is_empty() {
        "message".to_string()
    } else {
        name
    };
    Event { name, data }
}

#[cfg(test)]
mod tests {
    use std::io::BufReader;

    use super::*;

    fn events(input: &str) -> Vec<Event> {
        Reader::new(input.as_bytes())
            .collect::<io::Result<_>>()
            .unwrap()
    }

    fn event(name: &str, data: &str) -> Event {
        Event {
            name: name.to_string(),
            data: data.to_string(),
        }
    }

    #[test]
    fn reads_a_messages_api_stream() {
        let stream = "event: message_start\n\
            data: {\"type\":\"message_start\"}\n\
            \n\
            event: ping\n\
            data: {\"type\": \"ping\"}\n\
            \n\
            event: content_block_delta\n\
            data: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"du -ah\"}}\n\
            \n\
            event: message_stop\n\
            data: {\"type\":\"message_stop\"}\n\
            \n";
        assert_eq!(
            events(stream),
            [
                event("message_start", r#"{"type":"message_start"}"#),
                event("ping", r#"{"type": "ping"}"#),
                event(
                    "content_block_delta",
                    r#"{"type":"content_block_delta","delta":{"text":"du -ah"}}"#
                ),
                event("message_stop", r#"{"type":"message_stop"}"#),
            ]
        );
    }

    #[test]
    fn joins_multi_line_data_and_skips_comments() {
        let stream = ": keep-alive\nevent: x\ndata: one\nid: 7\ndata: two\n\n";
        assert_eq!(events(stream), [event("x", "one\ntwo")]);
    }

    #[test]
    fn handles_crlf_missing_space_and_default_name() {
        let stream = "data:no space\r\n\r\nevent: y\r\ndata: crlf\r\n\r\n";
        assert_eq!(
            events(stream),
            [event("message", "no space"), event("y", "crlf")]
        );
    }

    #[test]
    fn ignores_events_without_data_and_keeps_an_unterminated_last_event() {
        let stream = "event: lonely\n\nevent: last\ndata: tail";
        assert_eq!(events(stream), [event("last", "tail")]);
    }

    #[test]
    fn survives_events_split_across_reads() {
        // A one-byte buffer makes every read_line see the data arrive in pieces,
        // including inside the multi-byte characters.
        let stream = "event: delta\ndata: {\"text\":\"größte Dateien ─ ok\"}\n\n";
        let reader = BufReader::with_capacity(1, stream.as_bytes());
        let parsed: Vec<Event> = Reader::new(reader).collect::<io::Result<_>>().unwrap();
        assert_eq!(
            parsed,
            [event("delta", r#"{"text":"größte Dateien ─ ok"}"#)]
        );
    }
}
