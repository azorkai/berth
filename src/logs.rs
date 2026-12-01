//! Log storage: a bounded ring of lines with incremental filtering.

use std::collections::VecDeque;

use crate::ansi;
use crate::model::LogChunk;

/// A line is cut here so a runaway one-line payload cannot stall the UI.
pub const MAX_LINE_BYTES: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    /// Raw text, ANSI escapes included.
    pub text: String,
    pub stderr: bool,
    /// Engine timestamp (RFC 3339) when timestamps were requested.
    pub ts: Option<String>,
}

pub struct LogBuffer {
    lines: VecDeque<LogLine>,
    bytes: usize,
    max_lines: usize,
    max_bytes: usize,
    /// Sequence number of `lines[0]`; grows when the ring drops old lines.
    first_seq: u64,
    partial: [Vec<u8>; 2],
    timestamps: bool,
}

impl LogBuffer {
    pub fn new(max_lines: usize, max_bytes: usize, timestamps: bool) -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
            max_lines: max_lines.max(1),
            max_bytes: max_bytes.max(1024),
            first_seq: 0,
            partial: [Vec::new(), Vec::new()],
            timestamps,
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Sequence number one past the newest line.
    pub fn end_seq(&self) -> u64 {
        self.first_seq + self.lines.len() as u64
    }

    pub fn first_seq(&self) -> u64 {
        self.first_seq
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn get(&self, index: usize) -> Option<&LogLine> {
        self.lines.get(index)
    }

    pub fn get_seq(&self, seq: u64) -> Option<&LogLine> {
        seq.checked_sub(self.first_seq)
            .and_then(|i| self.lines.get(i as usize))
    }

    pub fn iter(&self) -> impl Iterator<Item = &LogLine> {
        self.lines.iter()
    }

    pub fn clear(&mut self) {
        self.first_seq += self.lines.len() as u64;
        self.lines.clear();
        self.bytes = 0;
        self.partial = [Vec::new(), Vec::new()];
    }

    /// Adds a chunk from the engine. Chunks may end mid-line; the rest is kept until its newline
    /// arrives.
    pub fn push_chunk(&mut self, chunk: &LogChunk) {
        let slot = chunk.stderr as usize;
        let mut buf = std::mem::take(&mut self.partial[slot]);
        buf.extend_from_slice(&chunk.data);
        let mut start = 0;
        while let Some(rel) = buf[start..].iter().position(|&b| b == b'\n') {
            let end = start + rel;
            self.push_line(&buf[start..end], chunk.stderr);
            start = end + 1;
        }
        buf.drain(..start);
        // A partial line without any newline for a long time must not grow without limit.
        if buf.len() > MAX_LINE_BYTES * 4 {
            let cut = std::mem::take(&mut buf);
            self.push_line(&cut, chunk.stderr);
        }
        self.partial[slot] = buf;
    }

    fn push_line(&mut self, raw: &[u8], stderr: bool) {
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        let mut text = String::from_utf8_lossy(raw).into_owned();
        let mut ts = None;
        if self.timestamps
            && let Some((t, rest)) = split_timestamp(&text)
        {
            ts = Some(t.to_string());
            text = rest.to_string();
        }
        if text.len() > MAX_LINE_BYTES {
            let mut cut = MAX_LINE_BYTES;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
            text.push_str(" …[line truncated]");
        }
        self.bytes += text.len() + ts.as_ref().map_or(0, String::len) + 48;
        self.lines.push_back(LogLine { text, stderr, ts });
        while self.lines.len() > self.max_lines || self.bytes > self.max_bytes {
            if let Some(old) = self.lines.pop_front() {
                self.bytes = self
                    .bytes
                    .saturating_sub(old.text.len() + old.ts.as_ref().map_or(0, String::len) + 48);
                self.first_seq += 1;
            } else {
                break;
            }
        }
    }

    /// All lines as plain text (no ANSI), for "copy all".
    pub fn to_plain_text(&self, with_ts: bool) -> String {
        let mut out = String::with_capacity(self.bytes);
        for l in &self.lines {
            if with_ts && let Some(ts) = &l.ts {
                out.push_str(ts);
                out.push(' ');
            }
            out.push_str(&ansi::strip(&l.text));
            out.push('\n');
        }
        out
    }
}

/// `2026-12-01T10:00:00.123456789Z message` -> (`2026-12-01T10:00:00.123456789Z`, `message`).
pub fn split_timestamp(line: &str) -> Option<(&str, &str)> {
    let (first, rest) = line.split_once(' ').unwrap_or((line, ""));
    let b = first.as_bytes();
    let looks_like_ts = b.len() >= 20
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[..4].iter().all(u8::is_ascii_digit);
    looks_like_ts.then_some((first, rest))
}

/// `2026-12-01T10:00:00.123456789Z` -> `10:00:00.123`.
pub fn short_time(ts: &str) -> &str {
    let Some(t) = ts.split_once('T').map(|x| x.1) else {
        return ts;
    };
    let end = t
        .find(['Z', '+'])
        .or_else(|| t.rfind('-'))
        .unwrap_or(t.len());
    let t = &t[..end];
    &t[..t.len().min(12)]
}

/// Incremental filter over a [`LogBuffer`]: remembers which sequence numbers match so new lines
/// are checked once and a long log is not re-scanned every frame.
#[derive(Default)]
pub struct LogFilter {
    query: String,
    needle: String,
    case_sensitive: bool,
    matches: VecDeque<u64>,
    scanned_to: u64,
}

impl LogFilter {
    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn is_active(&self) -> bool {
        !self.needle.is_empty()
    }

    pub fn set(&mut self, query: &str, case_sensitive: bool) {
        if query == self.query && case_sensitive == self.case_sensitive {
            return;
        }
        self.query = query.to_string();
        self.case_sensitive = case_sensitive;
        self.needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        self.matches.clear();
        self.scanned_to = 0;
    }

    pub fn matches_text(&self, plain: &str) -> bool {
        if self.needle.is_empty() {
            return true;
        }
        if self.case_sensitive {
            plain.contains(&self.needle)
        } else {
            plain.to_lowercase().contains(&self.needle)
        }
    }

    /// Brings the match list up to date with the buffer.
    pub fn update(&mut self, buf: &LogBuffer) {
        if !self.is_active() {
            self.matches.clear();
            self.scanned_to = buf.end_seq();
            return;
        }
        while self.matches.front().is_some_and(|&s| s < buf.first_seq()) {
            self.matches.pop_front();
        }
        let from = self.scanned_to.max(buf.first_seq());
        for seq in from..buf.end_seq() {
            if let Some(l) = buf.get_seq(seq)
                && self.matches_text(&ansi::strip(&l.text))
            {
                self.matches.push_back(seq);
            }
        }
        self.scanned_to = buf.end_seq();
    }

    /// Number of visible rows.
    pub fn row_count(&self, buf: &LogBuffer) -> usize {
        if self.is_active() {
            self.matches.len()
        } else {
            buf.len()
        }
    }

    /// Sequence number shown at `row`.
    pub fn row_seq(&self, buf: &LogBuffer, row: usize) -> Option<u64> {
        if self.is_active() {
            self.matches.get(row).copied()
        } else {
            (row < buf.len()).then(|| buf.first_seq() + row as u64)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(s: &str) -> LogChunk {
        LogChunk {
            stderr: false,
            data: s.as_bytes().to_vec(),
        }
    }

    #[test]
    fn splits_lines_across_chunks() {
        let mut b = LogBuffer::new(100, 1 << 20, false);
        b.push_chunk(&out("hel"));
        assert_eq!(b.len(), 0);
        b.push_chunk(&out("lo\nwor"));
        assert_eq!(b.len(), 1);
        assert_eq!(b.get(0).unwrap().text, "hello");
        b.push_chunk(&out("ld\r\n\nlast"));
        assert_eq!(b.len(), 3);
        assert_eq!(b.get(1).unwrap().text, "world");
        assert_eq!(b.get(2).unwrap().text, "");
    }

    #[test]
    fn stdout_and_stderr_partials_do_not_mix() {
        let mut b = LogBuffer::new(100, 1 << 20, false);
        b.push_chunk(&out("aa"));
        b.push_chunk(&LogChunk {
            stderr: true,
            data: b"bb\n".to_vec(),
        });
        b.push_chunk(&out("cc\n"));
        let v: Vec<_> = b.iter().map(|l| (l.text.as_str(), l.stderr)).collect();
        assert_eq!(v, vec![("bb", true), ("aacc", false)]);
    }

    #[test]
    fn ring_drops_oldest_by_lines_and_keeps_sequences() {
        let mut b = LogBuffer::new(3, 1 << 20, false);
        for i in 0..10 {
            b.push_chunk(&out(&format!("line {i}\n")));
        }
        assert_eq!(b.len(), 3);
        assert_eq!(b.first_seq(), 7);
        assert_eq!(b.end_seq(), 10);
        assert_eq!(b.get_seq(7).unwrap().text, "line 7");
        assert!(b.get_seq(6).is_none());
    }

    #[test]
    fn ring_respects_byte_cap() {
        let mut b = LogBuffer::new(1_000_000, 4096, false);
        let line = format!("{}\n", "x".repeat(500));
        for _ in 0..200 {
            b.push_chunk(&out(&line));
        }
        assert!(b.bytes() <= 4096, "{}", b.bytes());
        assert!(b.len() < 20);
        assert!(!b.is_empty());
    }

    #[test]
    fn huge_lines_are_truncated_and_invalid_utf8_survives() {
        let mut b = LogBuffer::new(10, 1 << 24, false);
        let mut data = "é".repeat(MAX_LINE_BYTES).into_bytes();
        data.push(b'\n');
        b.push_chunk(&LogChunk {
            stderr: false,
            data,
        });
        let l = b.get(0).unwrap();
        assert!(l.text.len() <= MAX_LINE_BYTES + 32);
        assert!(l.text.ends_with("[line truncated]"));
        b.push_chunk(&LogChunk {
            stderr: false,
            data: vec![0xff, b'o', b'k', b'\n'],
        });
        assert!(b.get(1).unwrap().text.ends_with("ok"));
    }

    #[test]
    fn unterminated_flood_is_flushed() {
        let mut b = LogBuffer::new(10, 1 << 24, false);
        b.push_chunk(&LogChunk {
            stderr: false,
            data: vec![b'a'; MAX_LINE_BYTES * 5],
        });
        assert_eq!(b.len(), 1);
    }

    #[test]
    fn timestamps_are_split_off() {
        let mut b = LogBuffer::new(10, 1 << 20, true);
        b.push_chunk(&out("2026-12-01T10:00:00.123456789Z server started\n"));
        b.push_chunk(&out("no timestamp here\n"));
        let l = b.get(0).unwrap();
        assert_eq!(l.ts.as_deref(), Some("2026-12-01T10:00:00.123456789Z"));
        assert_eq!(l.text, "server started");
        assert_eq!(b.get(1).unwrap().ts, None);
        assert_eq!(short_time("2026-12-01T10:00:00.123456789Z"), "10:00:00.123");
        assert_eq!(short_time("2026-12-01T10:00:00Z"), "10:00:00");
    }

    #[test]
    fn filter_is_incremental_and_follows_the_ring() {
        let mut b = LogBuffer::new(5, 1 << 20, false);
        let mut f = LogFilter::default();
        f.set("ERR", false);
        for i in 0..4 {
            b.push_chunk(&out(&format!("ok {i}\n")));
        }
        b.push_chunk(&out("\x1b[31merror\x1b[0m one\n"));
        f.update(&b);
        assert_eq!(f.row_count(&b), 1);
        let seq = f.row_seq(&b, 0).unwrap();
        assert!(b.get_seq(seq).unwrap().text.contains("error"));
        // Scrolls out of the ring: the match disappears with it.
        for i in 0..5 {
            b.push_chunk(&out(&format!("fine {i}\n")));
        }
        b.push_chunk(&out("ERR two\n"));
        f.update(&b);
        assert_eq!(f.row_count(&b), 1);
        assert!(
            b.get_seq(f.row_seq(&b, 0).unwrap())
                .unwrap()
                .text
                .contains("two")
        );
        // Case sensitivity.
        f.set("ERR", true);
        f.update(&b);
        assert_eq!(f.row_count(&b), 1);
        f.set("err", true);
        f.update(&b);
        assert_eq!(f.row_count(&b), 0);
        // No filter -> every line.
        f.set("", false);
        f.update(&b);
        assert_eq!(f.row_count(&b), b.len());
        assert_eq!(f.row_seq(&b, 0), Some(b.first_seq()));
    }

    #[test]
    fn plain_text_export() {
        let mut b = LogBuffer::new(10, 1 << 20, true);
        b.push_chunk(&out("2026-12-01T10:00:00Z \x1b[32mgreen\x1b[0m\n"));
        assert_eq!(b.to_plain_text(false), "green\n");
        assert_eq!(b.to_plain_text(true), "2026-12-01T10:00:00Z green\n");
    }
}
