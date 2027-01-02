//! Expressions embedded in markup.

use tsrs_ast::Kind;
use tsrs_scanner::lookup_keyword;
use web_syntax::script::pattern_end;

/// What to add after `text` to close every bracket, string and comment it opens. None if it closes one it did not
/// open: such text would end the code it is embedded in.
pub fn closers(text: &str) -> Option<String> {
    closers_with(text, pattern_end)
}

/// `closers` with what finds the end of a regular expression.
pub fn closers_with(
    text: &str,
    pattern_end: impl Fn(&str, usize) -> Option<usize>,
) -> Option<String> {
    let bytes = text.as_bytes();
    // `` ` `` marks a template string; a `{` on top of it is a substitution.
    let mut stack: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if stack.last() == Some(&b'`') {
            match byte {
                b'\\' => i += 1,
                b'`' => {
                    stack.pop();
                }
                b'$' if bytes.get(i + 1) == Some(&b'{') => {
                    stack.push(b'{');
                    i += 1;
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => {
                i += 1;
                while i < bytes.len() && bytes[i] != byte {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                if i >= bytes.len() {
                    let mut result = String::from(byte as char);
                    close(&stack, &mut result);
                    return Some(result);
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i += memchr::memchr(b'\n', &bytes[i..]).unwrap_or(bytes.len() - i);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let Some(end) = memchr::memmem::find(&bytes[i + 2..], b"*/") else {
                    let mut result = "*/".to_string();
                    close(&stack, &mut result);
                    return Some(result);
                };
                i += end + 3;
            }
            b'/' if let Some(end) = pattern_end(text, i) => i = end - 1,
            b'(' | b'[' | b'{' | b'`' => stack.push(byte),
            b')' | b']' | b'}' => {
                let open = match byte {
                    b')' => b'(',
                    b']' => b'[',
                    _ => b'{',
                };
                if stack.pop() != Some(open) {
                    return None;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let mut result = String::new();
    close(&stack, &mut result);
    Some(result)
}

fn close(stack: &[u8], result: &mut String) {
    result.extend(stack.iter().rev().map(|open| match open {
        b'(' => ')',
        b'[' => ']',
        b'{' => '}',
        _ => '`',
    }));
}

pub fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || matches!(c, '_' | '$'))
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}

/// Whether the text is a word such as `class`, which can name a property but no variable.
pub fn is_reserved(text: &str) -> bool {
    (Kind::FIRST_RESERVED_WORD..=Kind::LAST_RESERVED_WORD).contains(&lookup_keyword(text))
}

/// Whether the text has no code, only whitespace and comments.
pub fn is_blank(text: &str) -> bool {
    let mut rest = text.trim_start();
    loop {
        let comment = if rest.starts_with("//") {
            rest.find(['\n', '\r', '\u{2028}', '\u{2029}'])
        } else if rest.starts_with("/*") {
            rest.find("*/").map(|end| end + 2)
        } else {
            return rest.is_empty();
        };
        rest = comment.map_or("", |end| rest[end..].trim_start());
    }
}

/// `my-name` -> `myName`
pub fn camelize(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    let mut upper = false;
    for c in name.chars() {
        if c == '-' {
            upper = true;
        } else if std::mem::take(&mut upper) {
            result.extend(c.to_uppercase());
        } else {
            result.push(c);
        }
    }
    result
}

pub fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// `text` as a double-quoted string.
pub fn quoted(text: &str) -> String {
    let mut result = String::with_capacity(text.len() + 2);
    tsrs_core::json::write_compact_string(&mut result, text);
    result
}

/// Where `scan_to` ends, outside of all brackets, strings and comments.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// At the `}` that closes what the scan started in.
    Brace,
    Comma,
    /// At a comma or an opening parenthesis after a space.
    CommaOrKey,
}

/// The offset from `from` where the scan stops, or the end of the text.
pub fn scan_to(text: &str, from: usize, stop: Stop) -> usize {
    let bytes = text.as_bytes();
    let mut stack: Vec<u8> = Vec::new();
    let mut i = from;
    while i < bytes.len() {
        let byte = bytes[i];
        if stack.last() == Some(&b'`') {
            match byte {
                b'\\' => i += 1,
                b'`' => {
                    stack.pop();
                }
                b'$' if bytes.get(i + 1) == Some(&b'{') => {
                    stack.push(b'{');
                    i += 1;
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        if stack.is_empty() {
            let is_stop = match stop {
                Stop::Brace => byte == b'}',
                Stop::Comma => matches!(byte, b',' | b'}'),
                Stop::CommaOrKey => {
                    matches!(byte, b',' | b'}')
                        || byte == b'(' && i > from && bytes[i - 1].is_ascii_whitespace()
                }
            };
            if is_stop {
                return i;
            }
        }
        match byte {
            b'"' | b'\'' => {
                // A quote without its pair on the line is an apostrophe or text still being written.
                let mut end = i + 1;
                while end < bytes.len() && bytes[end] != byte && bytes[end] != b'\n' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                if bytes.get(end) == Some(&byte) {
                    i = end;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i += memchr::memchr(b'\n', &bytes[i..]).unwrap_or(bytes.len() - i);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = memchr::memmem::find(&bytes[i + 2..], b"*/")
                    .map_or(bytes.len(), |end| i + 2 + end + 1);
            }
            b'/' if let Some(end) = pattern_end(&text[from..], i - from) => i = from + end - 1,
            b'(' | b'[' | b'{' | b'`' => stack.push(byte),
            b')' | b']' | b'}' => {
                stack.pop();
            }
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}
