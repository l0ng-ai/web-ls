use crate::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionEncoding {
    Utf8,
    Utf16,
}

/// Converts between byte offsets and line/character positions.
#[derive(Clone, Debug)]
pub struct LineIndex {
    starts: Vec<u32>,
}

impl LineIndex {
    pub fn new(text: &str) -> LineIndex {
        let mut starts = vec![0];
        let bytes = text.as_bytes();
        for i in memchr::memchr2_iter(b'\n', b'\r', bytes) {
            // `\r\n` is one line break, counted at its `\n`.
            if bytes[i] == b'\n' || bytes.get(i + 1) != Some(&b'\n') {
                starts.push(i as u32 + 1);
            }
        }
        LineIndex { starts }
    }

    pub fn position(&self, text: &str, offset: u32, encoding: PositionEncoding) -> (u32, u32) {
        let mut offset = (offset as usize).min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = self.starts.partition_point(|&start| start as usize <= offset) - 1;
        let before = &text[self.starts[line] as usize..offset];
        let character = match encoding {
            PositionEncoding::Utf8 => before.len(),
            PositionEncoding::Utf16 => before.chars().map(char::len_utf16).sum(),
        };
        (line as u32, character as u32)
    }

    /// The offset of a position; one past the end of a line or file is clamped to it.
    pub fn offset(&self, text: &str, line: u32, character: u32, encoding: PositionEncoding) -> u32 {
        let Some(&start) = self.starts.get(line as usize) else {
            return text.len() as u32;
        };
        let end = self.starts.get(line as usize + 1).map_or(text.len(), |&end| end as usize);
        let content = text[start as usize..end].trim_end_matches(['\n', '\r']);
        let mut units = 0;
        for (i, c) in content.char_indices() {
            let width = match encoding {
                PositionEncoding::Utf8 => c.len_utf8(),
                PositionEncoding::Utf16 => c.len_utf16(),
            };
            if units + width as u32 > character {
                return start + i as u32;
            }
            units += width as u32;
        }
        start + content.len() as u32
    }

    pub fn line_span(&self, text: &str, line: u32) -> Span {
        let start = self.starts.get(line as usize).map_or(text.len(), |&start| start as usize);
        let end = self.starts.get(line as usize + 1).map_or(text.len(), |&end| end as usize);
        Span::new(start, end)
    }
}
