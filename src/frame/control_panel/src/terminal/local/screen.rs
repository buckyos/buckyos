use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::collections::VecDeque;

const HISTORY_BYTES: usize = 2 * 1024 * 1024;
const HISTORY_LINES: usize = 5000;
const OFFSET_LIMIT: usize = 4096;

pub(super) struct Screen {
    cols: u16,
    rows: u16,
    cursor: u64,
    total_bytes: u64,
    offsets: VecDeque<u64>,
    history: VecDeque<u8>,
    lines: usize,
    checkpoint: Option<vt100::Parser>,
}

impl Screen {
    pub(super) fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            cursor: 0,
            total_bytes: 0,
            offsets: VecDeque::new(),
            history: VecDeque::new(),
            lines: 0,
            checkpoint: None,
        }
    }

    pub(super) fn cursor(&self) -> u64 {
        self.cursor
    }

    fn advance(&mut self) {
        self.offsets.push_front(self.total_bytes);
        if self.offsets.len() > OFFSET_LIMIT {
            self.offsets.pop_back();
        }
        self.cursor += 1;
    }

    pub(super) fn resize(&mut self, cols: u16, rows: u16) {
        if (self.cols, self.rows) == (cols, rows) {
            return;
        }
        self.advance();
        self.cols = cols;
        self.rows = rows;
        if let Some(parser) = &mut self.checkpoint {
            parser.screen_mut().set_size(rows, cols);
        }
    }

    pub(super) fn append(&mut self, bytes: &[u8]) {
        self.advance();
        self.total_bytes += bytes.len() as u64;
        self.history.extend(bytes);
        self.lines += bytes.iter().filter(|&&b| b == b'\n').count();
        if self.history.len() <= HISTORY_BYTES && self.lines <= HISTORY_LINES {
            return;
        }
        let (count, lines) = cutoff(&self.history, self.lines);
        let parser = self
            .checkpoint
            .get_or_insert_with(|| vt100::Parser::new(self.rows, self.cols, 0));
        let (a, b) = self.history.as_slices();
        parser.process(&a[..a.len().min(count)]);
        if count > a.len() {
            parser.process(&b[..count - a.len()]);
        }
        if count == self.history.len() {
            parser.process(b"\x18");
        }
        self.history.drain(..count);
        self.lines -= lines;
    }

    fn delta_size(&self, after: u64) -> Option<usize> {
        let diff = self.cursor.checked_sub(after)?;
        if diff == 0 {
            return Some(0);
        }
        let start = self.offsets.get(usize::try_from(diff - 1).ok()?)?;
        let count = usize::try_from(self.total_bytes - start).ok()?;
        (count <= self.history.len()).then_some(count)
    }

    fn restore(&self) -> Vec<u8> {
        let Some(parser) = &self.checkpoint else {
            return Vec::new();
        };
        let screen = parser.screen();
        if !screen.alternate_screen() {
            return screen.state_formatted();
        }
        let mut primary = vt100::Parser::new(self.rows, self.cols, 0);
        *primary.screen_mut() = screen.clone();
        primary.process(b"\x1b[?1049l");
        let mut bytes = primary.screen().state_formatted();
        bytes.extend_from_slice(b"\x1b[?1049h");
        bytes.extend(screen.state_formatted());
        bytes
    }

    pub(super) fn snapshot(&self, after: Option<u64>) -> Value {
        let delta = after.and_then(|seq| self.delta_size(seq));
        let mut data = if delta.is_some() {
            Vec::new()
        } else {
            self.restore()
        };
        let start = self.history.len() - delta.unwrap_or(self.history.len());
        data.extend(self.history.range(start..).copied());
        json!({
            "cols": self.cols,
            "rows": self.rows,
            "cursor": self.cursor,
            "data": STANDARD.encode(data),
            "reset": delta.is_none(),
            "truncated": self.checkpoint.is_some(),
        })
    }
}

fn cutoff(bytes: &VecDeque<u8>, total_lines: usize) -> (usize, usize) {
    enum State {
        Text,
        Escape,
        Csi,
        String,
    }
    use State::*;
    let mut state = Text;
    let mut lines = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        let count = index + 1;
        lines += usize::from(byte == b'\n');
        state = match (state, byte) {
            (_, 0x1b) => Escape,
            (_, 0x18 | 0x1a) | (String, 0x07) => Text,
            (Escape, b'[') => Csi,
            (Escape, b']' | b'P' | b'X' | b'^' | b'_') => String,
            (Escape, 0x20..=0x2f) => Escape,
            (Escape, _) | (Csi, 0x40..=0x7e) => Text,
            (state, _) => state,
        };
        if bytes.len() - count <= HISTORY_BYTES
            && total_lines - lines <= HISTORY_LINES
            && matches!(state, Text)
            && !matches!(bytes.get(count), Some(0x80..=0xbf))
        {
            return (count, lines);
        }
    }
    (bytes.len(), lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(v: &Value) -> Vec<u8> {
        STANDARD.decode(v["data"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn deltas_are_ordered_and_keep_incomplete_escape_and_utf8_bytes() {
        let mut screen = Screen::new(96, 24);
        screen.append(b"\x1b[3");
        let mut bytes = data(&screen.snapshot(None));
        let seq = screen.cursor();
        screen.append(b"1m\xe7\xbc");
        screen.resize(114, 33);
        screen.append(b"\x96\x1b[0m");
        let delta = screen.snapshot(Some(seq));
        assert_eq!(delta["reset"], false);
        assert_eq!(delta["cols"], 114);
        bytes.extend(data(&delta));
        assert_eq!(bytes, "\x1b[31m编\x1b[0m".as_bytes());
        assert_eq!(bytes, data(&screen.snapshot(None)));
        assert!(data(&screen.snapshot(Some(screen.cursor()))).is_empty());
    }

    #[test]
    fn truncation_keeps_primary_and_alternate_screen_and_cursor() {
        let mut screen = Screen::new(96, 24);
        screen.append("shell\x1b[?1049h\x1b[4;6H编译".as_bytes());
        screen.append(&vec![0; HISTORY_BYTES]);
        let snap = screen.snapshot(Some(0));
        assert_eq!(snap["truncated"], true);
        assert_eq!(snap["reset"], true);
        assert!(screen.history.len() <= HISTORY_BYTES);
        let mut replay = vt100::Parser::new(24, 96, 0);
        replay.process(&data(&snap));
        assert!(replay.screen().alternate_screen());
        assert_eq!(replay.screen().cursor_position(), (3, 9));
        assert!(replay.screen().contents().contains("编译"));
        replay.process(b"\x1b[?1049l");
        assert!(replay.screen().contents().contains("shell"));
    }

    #[test]
    fn line_limit_keeps_tail_and_resets_stale_clients() {
        let mut screen = Screen::new(80, 24);
        screen.append(&b"line\r\n".repeat(HISTORY_LINES + 60));
        let seq = screen.cursor();
        screen.append(b"end");
        assert_eq!(screen.lines, HISTORY_LINES);
        assert_eq!(screen.snapshot(Some(0))["reset"], true);
        assert_eq!(data(&screen.snapshot(Some(seq))), b"end");
        assert!(data(&screen.snapshot(None)).ends_with(b"end"));
    }
}
