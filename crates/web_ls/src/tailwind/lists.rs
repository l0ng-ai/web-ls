//! Where a document has lists of classes. As the language server of Tailwind finds them: in class attributes, whatever
//! their quotes, in each string of an expression that is the value of one, and after `@apply`.

use std::borrow::Cow;

use memchr::memmem;
use web_index::FileKind;
use web_syntax::{Span, html};

use crate::document::Document;

/// Longer words are not classes.
pub const MAX_CLASS: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// In quotes, with the character that ends them.
    List(u8),
    /// `[…]` of a class, where quotes do not end the list.
    Brackets,
    /// `{…}`, whose strings are lists.
    Expression,
    /// The value of a bound attribute, in quotes itself.
    Bound(u8),
}

/// The lists in the value of an attribute that starts at `start`. A list ends where an expression in it starts.
/// Each byte that is read takes one from `budget`: attributes can be in the values of others, and those can be open.
fn read_value(text: &str, start: usize, is_bound: bool, budget: &mut usize, lists: &mut Vec<Span>) {
    let bytes = text.as_bytes();
    let first = match bytes.get(start) {
        Some(b'{') => State::Expression,
        Some(&quote @ (b'"' | b'\'')) if is_bound => State::Bound(quote),
        Some(&quote @ (b'"' | b'\'' | b'`')) if !is_bound => State::List(quote),
        _ => return,
    };
    let mut states = vec![first];
    let mut from = start + 1;
    let mut i = start + 1;
    while let (Some(&state), Some(&b)) = (states.last(), bytes.get(i)) {
        let Some(rest) = budget.checked_sub(1) else {
            return;
        };
        *budget = rest;
        let is_escaped = bytes[i - 1] == b'\\';
        let mut end = |from: usize| lists.push(Span::new(from, i));
        match state {
            _ if is_escaped => {}
            State::List(quote) if b == quote => {
                end(from);
                states.pop();
            }
            State::List(b'"') if b == b'[' => states.push(State::Brackets),
            State::List(quote) if b == b'{' && (quote != b'`' || bytes[i - 1] == b'$') => {
                end(from);
                states.push(State::Expression);
            }
            State::List(_) if b == b'}' => {
                end(from);
                states.pop();
            }
            State::Brackets if b == b']' || b.is_ascii_whitespace() => {
                states.pop();
            }
            State::Expression | State::Bound(_) => match b {
                b'{' if state == State::Expression => states.push(State::Expression),
                b'}' if state == State::Expression => {
                    states.pop();
                    from = i + 1;
                }
                _ if state == State::Bound(b) => {
                    states.pop();
                }
                b'"' | b'\'' | b'`' => {
                    states.push(State::List(b));
                    from = i + 1;
                }
                _ => {}
            },
            _ => {}
        }
        i += 1;
    }
    // While it is written the quotes are open.
    if matches!(states.last(), Some(State::List(_) | State::Brackets)) {
        lists.push(Span::new(from, i.min(bytes.len())));
    }
}

/// The lists in the class attributes of markup or JSX.
fn attributes(text: &str, is_markup: bool, lists: &mut Vec<Span>) {
    let bytes = text.as_bytes();
    let mut budget = bytes.len() * 8;
    for found in memmem::find_iter(bytes, b"lass") {
        let Some(mut start) = found.checked_sub(1).filter(|at| matches!(bytes[*at], b'c' | b'C'))
        else {
            continue;
        };
        let mut end = found + 4;
        let is_ng = text[..start].ends_with("ng");
        if is_ng {
            start -= 2;
        } else if let Some(more) =
            ["Name", ":list"].into_iter().find(|more| text[end..].starts_with(more))
        {
            end += more.len();
        }
        let is_bracketed = text[..start].ends_with('[') && bytes.get(end) == Some(&b']');
        if is_bracketed {
            start -= 1;
            end += 1;
        }
        let Some(before) = start.checked_sub(1).map(|at| bytes[at]) else {
            continue;
        };
        if !(before.is_ascii_whitespace() || matches!(before, b':' | b'(')) {
            continue;
        }
        let rest = text[end..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let value = text.len() - rest.trim_start().len();
        if matches!(bytes.get(value), Some(b'"' | b'\'' | b'`' | b'{')) {
            read_value(text, value, is_bracketed || before == b':', &mut budget, lists);
        } else if is_markup && !is_bracketed && before != b':' {
            let length = text[value..]
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(text.len() - value);
            lists.push(Span::new(value, value + length));
        }
    }
}

/// The classes of `@apply` in a stylesheet.
fn applied(text: &str, offset: usize, lists: &mut Vec<Span>) {
    for at in memmem::find_iter(text.as_bytes(), b"@apply") {
        let from = at + "@apply".len();
        let rest = &text[from..];
        let rest = rest.find("@apply").map_or(rest, |n| &rest[..n]);
        let end = from + rest.find([';', '}']).unwrap_or(rest.len());
        let list = &text[from..end];
        let list = list.trim_end().strip_suffix("!important").unwrap_or(list);
        lists.push(Span::new(offset + from, offset + from + list.len()));
    }
}

fn blank(text: &mut Cow<'_, str>, start: usize, end: usize) {
    // Every byte that is not a line break is one space, so offsets stay.
    let blanks: String =
        text[start..end].bytes().map(|b| if b == b'\n' { '\n' } else { ' ' }).collect();
    text.to_mut().replace_range(start..end, &blanks);
}

/// The text without what is between `open` and `close`.
fn without<'t>(text: &'t str, open: &str, close: &str) -> Cow<'t, str> {
    let mut result = Cow::Borrowed(text);
    let mut from = 0;
    while let Some(start) =
        memmem::find(&text.as_bytes()[from..], open.as_bytes()).map(|n| from + n)
    {
        let inner = start + open.len();
        from = memmem::find(&text.as_bytes()[inner..], close.as_bytes())
            .map_or(text.len(), |n| inner + n + close.len());
        blank(&mut result, start, from);
    }
    result
}

/// A script or stylesheet without its comments.
pub fn without_comments(text: &str, is_script: bool) -> Cow<'_, str> {
    let mut result = Cow::Borrowed(text);
    if memmem::find(text.as_bytes(), b"//").is_none()
        && memmem::find(text.as_bytes(), b"/*").is_none()
    {
        return result;
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'"' | b'\'' | b'`' if is_script || b != b'`' => {
                i += 1;
                // The apostrophes of JSX text end with the line.
                while i < bytes.len() && bytes[i] != b && (b == b'`' || bytes[i] != b'\n') {
                    i += 1 + usize::from(bytes[i] == b'\\');
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*')
                || is_script && bytes.get(i + 1) == Some(&b'/') =>
            {
                let close = if bytes[i + 1] == b'/' { "\n" } else { "*/" };
                let end = text[i + 2..].find(close).map_or(text.len(), |n| i + 2 + n + close.len());
                blank(&mut result, i, end);
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    result
}

/// The text of a `<script>` or `<style>` that starts at `start`, and whether it is a script.
fn raw_text(text: &str, start: usize) -> Option<(Span, bool)> {
    let rest = &text[start + 1..];
    let (after, tag, is_script) = if let Some(after) = rest.strip_prefix("script") {
        (after, "script", true)
    } else {
        (rest.strip_prefix("style")?, "style", false)
    };
    if !after.starts_with(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '/')) {
        return None;
    }
    let inner = after.find('>').map_or(text.len(), |n| text.len() - after.len() + n + 1);
    if text[..inner].ends_with("/>") {
        return None;
    }
    Some((Span::new(inner, html::find_closing_tag(text, inner, tag)), is_script))
}

/// The stylesheets of a document without their comments, each with its place.
pub fn styles(document: &Document) -> Vec<(usize, Cow<'_, str>)> {
    let text = &*document.text;
    match document.kind {
        FileKind::Style(_) => vec![(0, without_comments(text, false))],
        FileKind::Script => Vec::new(),
        FileKind::Markup => {
            let markup = without(text, "<!--", "-->");
            let (mut from, mut result) = (0, Vec::new());
            while let Some(start) = memmem::find(&text.as_bytes()[from..], b"<s").map(|n| from + n)
            {
                from = start + 2;
                if let Some((inner, is_script)) = raw_text(text, start) {
                    from = inner.end as usize;
                    if !is_script && markup.as_bytes()[start] != b' ' {
                        let style = without_comments(inner.text(text), false);
                        result.push((inner.start as usize, style));
                    }
                }
            }
            result
        }
    }
}

/// Every list, also those without a class in them.
pub fn all(document: &Document) -> Vec<Span> {
    let text = &*document.text;
    let mut lists = Vec::new();
    if memmem::find(text.as_bytes(), b"@apply").is_some() {
        for (offset, style) in styles(document) {
            applied(&style, offset, &mut lists);
        }
    }
    match document.kind {
        FileKind::Style(_) => {}
        FileKind::Script => attributes(&without_comments(text, true), false, &mut lists),
        FileKind::Markup => {
            let mut markup = without(text, "<!--", "-->");
            let mut from = 0;
            while let Some(start) = memmem::find(&text.as_bytes()[from..], b"<s").map(|n| from + n)
            {
                from = start + 2;
                let Some((inner, is_script)) = raw_text(text, start) else {
                    continue;
                };
                let (opening, script) = (&text[start..inner.start as usize], inner.text(text));
                let has = |names: &[&str]| names.iter().any(|name| opening.contains(name));
                let inner = inner.start as usize..inner.end as usize;
                from = inner.end;
                if markup.as_bytes()[start] == b' ' {
                    continue;
                }
                if is_script && has(&["tsx", "jsx", "babel"]) {
                    if let Cow::Owned(script) = without_comments(script, true) {
                        markup.to_mut().replace_range(inner, &script);
                    }
                } else if !is_script || !has(&["text/html", "x-template", "x-handlebars"]) {
                    blank(&mut markup, inner.start, inner.end);
                }
            }
            attributes(&markup, true, &mut lists);
        }
    }
    lists.sort_unstable_by_key(|list| (list.start, list.end));
    // An element in the value of an attribute has attributes of its own.
    lists.dedup();
    lists
}

/// The list at the cursor.
pub fn at(document: &Document, offset: u32) -> Option<Span> {
    all(document)
        .into_iter()
        .filter(|list| list.touches(offset))
        .min_by_key(|list| list.end - list.start)
}

/// The classes of a list with their places.
pub fn words(text: &str, list: Span) -> Vec<(Span, &str)> {
    let start = list.start as usize;
    let written = if text[..start].ends_with("@apply") {
        without(list.text(text), "/*", "*/")
    } else {
        Cow::Borrowed(list.text(text))
    };
    written
        .split_ascii_whitespace()
        .filter(|word| word.len() <= MAX_CLASS)
        .map(|word| {
            let at = start + word.as_ptr().addr() - written.as_ptr().addr();
            (Span::new(at, at + word.len()), &text[at..at + word.len()])
        })
        .collect()
}
