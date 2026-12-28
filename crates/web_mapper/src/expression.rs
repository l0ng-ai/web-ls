//! Expressions embedded in markup.

/// What to add after `text` to close every bracket, string and comment it opens. None if it closes one it did not
/// open: such text would end the code it is embedded in.
pub fn closers(text: &str) -> Option<String> {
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
