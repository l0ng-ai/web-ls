//! Where a template has expressions, also those that are still being written, and so where it can name a pipe.

use web_syntax::script::{angular_pattern_end, is_after_value};

use super::{Parser, block_name, is_tag_end, is_word, names_of_pipes};
use crate::code::Span;

/// Whether the `|` at `bar` in a template is in an expression, so that the name of a pipe belongs after it.
///
/// That can be in a handler or in `track`, too, where Angular has no pipes and says so. The template is read by the rules
/// of Angular's lexer and only up to there: what follows an unfinished expression says nothing about it.
pub fn is_before_pipe_name(source: &str, bar: usize) -> bool {
    Scanner::new(source, bar, 0).is_in_expression()
}

/// The names of the pipes in a template, also in its comments: what is there was a part of it, and can be again.
pub fn pipe_names(source: &str) -> Vec<Span> {
    let mut scanner = Scanner::new(source, usize::MAX, 0);
    scanner.is_in_expression();
    scanner.found.into_iter().flat_map(|span| names_of_pipes(source, span)).collect()
}

/// Where the `@let` whose text is at `pos` ends. None if it is still being written.
pub(super) fn end_of_let(source: &str, pos: usize) -> Option<usize> {
    let mut scanner = Scanner::new(source, usize::MAX, pos);
    scanner.expression(source.len(), End::Let, false);
    scanner.rest().starts_with(';').then_some(scanner.pos)
}

/// What an expression ends with, other than the end of the text it is in.
#[derive(Clone, Copy, PartialEq)]
enum End {
    /// `}}`, whatever is open.
    Braces,
    /// The same outside of attributes, where a tag ends it, too.
    BracesOrTag,
    /// The comma after the value of a message.
    Comma,
    /// The end of a block's parameter, or markup after one that is not closed yet.
    Parameter,
    /// The same of `@let`.
    Let,
    Nothing,
}

/// Where Angular's lexer ends the parameter of a block or the value of `@let`, before it reads the expression: that can
/// be in a regular expression. None if it does not end.
fn end_of_statement(code: &str, with: End) -> Option<usize> {
    let mut depth = 0;
    let mut quote = None;
    let mut bytes = code.bytes().enumerate();
    while let Some((at, byte)) = bytes.next() {
        match byte {
            b'\\' => {
                bytes.next();
            }
            _ if quote.is_some() => quote = quote.filter(|open| *open != byte),
            b'"' | b'\'' | b'`' => quote = Some(byte),
            b';' => return Some(at),
            b')' if with == End::Parameter && depth == 0 => return Some(at),
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Each method moves on past what it reads and returns whether the bar is in an expression there.
struct Scanner<'a> {
    source: &'a str,
    /// `usize::MAX` to read all of the template.
    bar: usize,
    pos: usize,
    /// The expressions up to the position that can have pipes.
    found: Vec<Span>,
    /// A comment has no others in it.
    is_comment: bool,
    /// Whether a block or `@let` can be without its end: then it ends where markup seems to start.
    is_unfinished: bool,
}

impl<'a> Scanner<'a> {
    fn new(source: &'a str, bar: usize, pos: usize) -> Self {
        let is_unfinished = bar != usize::MAX;
        Scanner { source, bar, pos, found: Vec::new(), is_comment: false, is_unfinished }
    }

    fn is_in_expression(&mut self) -> bool {
        while self.pos <= self.bar && self.pos < self.source.len() {
            if self.text() {
                return true;
            }
        }
        false
    }

    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn skip_to(&mut self, needle: &str) {
        self.pos = self.rest().find(needle).map_or(self.source.len(), |n| self.pos + n);
    }

    fn skip_past(&mut self, needle: &str) {
        self.skip_to(needle);
        self.pos = (self.pos + needle.len()).min(self.source.len());
    }

    fn skip_while(&mut self, is_skipped: impl Fn(char) -> bool) {
        self.pos += self.rest().len() - self.rest().trim_start_matches(is_skipped).len();
    }

    /// Skips the text if it is the next one after whitespace.
    fn skip(&mut self, text: &str) -> bool {
        self.skip_while(char::is_whitespace);
        let is_next = self.rest().starts_with(text);
        self.pos += if is_next { text.len() } else { 0 };
        is_next
    }

    /// Skips the word if it is the next one.
    fn word(&mut self, word: &str) -> bool {
        self.skip_while(char::is_whitespace);
        let is_next = self.rest().strip_prefix(word).is_some_and(|rest| !rest.starts_with(is_word));
        is_next && self.skip(word)
    }

    /// Text up to the next markup, and that.
    fn text(&mut self) -> bool {
        self.skip_while(|c| !matches!(c, '<' | '{' | '@'));
        let rest = self.rest();
        if rest.starts_with("<!--") && !self.is_comment {
            let start = self.pos + "<!--".len();
            self.skip_past("-->");
            if self.bar == usize::MAX {
                let mut comment = Scanner::new(&self.source[..self.pos], self.bar, start);
                comment.is_comment = true;
                comment.is_in_expression();
                self.found.append(&mut comment.found);
            }
        } else if rest.starts_with("</") {
            self.skip_past(">");
        } else if rest.starts_with("{{") {
            return self.interpolation(self.source.len(), End::BracesOrTag);
        } else {
            let is_name = rest
                .get(1..)
                .is_some_and(|name| name.starts_with(|c: char| c.is_ascii_alphabetic()));
            self.pos += 1;
            match rest.as_bytes().first() {
                Some(b'<') if is_name => return self.element(),
                Some(b'@') => return self.block(),
                Some(b'{') => return self.message(),
                _ => {}
            }
        }
        false
    }

    fn interpolation(&mut self, end: usize, with: End) -> bool {
        self.pos += 2;
        self.expression(end, with, true)
    }

    fn element(&mut self) -> bool {
        let start = self.pos;
        self.skip_while(|c| !is_tag_end(c));
        let tag = &self.source[start..self.pos];
        let mut parser = Parser { source: self.source, pos: self.pos, open: Vec::new() };
        let mut attributes = Vec::new();
        let is_closed = parser.attributes(&mut attributes);
        for (name, value) in attributes {
            let Some(value) = value else {
                continue;
            };
            let (name, end) = (name.text(self.source), value.end as usize);
            let bare = name.strip_prefix("data-").unwrap_or(name);
            self.pos = value.start as usize;
            let is_found = if bare.starts_with(['[', '(', '*'])
                || bare.starts_with("bind-")
                || bare.starts_with("on-")
            {
                // A handler has no pipes, and since Angular 22 `data-bind-title` is an attribute like any other.
                let is_value = bare == name && !bare.starts_with('(') && !bare.starts_with("on-");
                self.expression(end, End::Nothing, is_value)
            } else {
                // `title="{{ name }}"`
                self.interpolations(end)
            };
            if is_found {
                return true;
            }
        }
        self.pos = parser.pos;
        let is_tag = |own: &str| tag.eq_ignore_ascii_case(own);
        if !is_closed && ["script", "style", "textarea"].into_iter().any(is_tag) {
            let start = self.pos;
            let is_end = |at: &usize| {
                let name = self.source.as_bytes().get(at + 2..at + 2 + tag.len());
                name.is_some_and(|name| name.eq_ignore_ascii_case(tag.as_bytes()))
            };
            let mut closing = self.rest().match_indices("</").map(|(at, _)| start + at);
            self.pos = closing.find(is_end).unwrap_or(self.source.len());
            if is_tag("textarea") {
                let end = std::mem::replace(&mut self.pos, start);
                return self.interpolations(end);
            }
        }
        false
    }

    /// Text up to `end` that has no markup but `{{ }}`.
    fn interpolations(&mut self, end: usize) -> bool {
        while self.pos <= self.bar {
            let Some(next) = self.source[self.pos..end].find("{{") else {
                break;
            };
            self.pos += next;
            if self.interpolation(end, End::Braces) {
                return true;
            }
        }
        self.pos = end;
        false
    }

    /// `@name (parameters) {` or `@let name = expression;`
    fn block(&mut self) -> bool {
        let Some(name) = block_name(self.rest()) else {
            return false;
        };
        self.pos += name.len();
        let name = match name {
            "else" if self.word("if") => "else if",
            // `@default never (expression);`
            "default" if self.word("never") => "default",
            _ => name,
        };
        if name == "let" {
            self.skip_while(char::is_whitespace);
            self.skip_while(is_word);
            return self.skip("=") && self.expression(self.source.len(), End::Let, true);
        }
        if self.skip("(") {
            let mut is_first = true;
            loop {
                while self.skip(";") {}
                let is_value = match name {
                    "if" | "else if" | "switch" | "case" | "default" => is_first,
                    "for" if is_first => {
                        // `@for ((item of items); track item)`
                        while self.skip("(") {}
                        self.skip_while(char::is_whitespace);
                        self.skip_while(is_word);
                        self.word("of")
                    }
                    "for" => self.word("track"),
                    "defer" => {
                        let _ = self.word("prefetch") || self.word("hydrate");
                        self.word("when")
                    }
                    "error" => self.word("when"),
                    _ => false,
                };
                if self.expression(self.source.len(), End::Parameter, is_value) {
                    return is_value;
                }
                if self.pos > self.bar {
                    return false;
                }
                is_first = false;
                if !self.skip(";") {
                    break;
                }
            }
            self.skip(")");
        }
        self.skip("{");
        false
    }

    /// The value of `{value, plural, =1 {one} other {more}}`, after the first brace.
    fn message(&mut self) -> bool {
        let (start, bar) = (self.pos, self.bar);
        // shortcut: no longer value is found, or text with many braces would be read to its end for each.
        let end = self.source.floor_char_boundary(start + 500);
        self.bar = usize::MAX;
        self.expression(end, End::Comma, false);
        self.bar = bar;
        let comma = self.pos;
        let is_message = self.skip(",")
            && ["plural", "select", "selectordinal"].into_iter().any(|kind| self.word(kind))
            && (bar != usize::MAX || self.skip(","));
        self.pos = start;
        is_message && self.expression(comma, End::Nothing, true)
    }

    /// An expression that starts at the position, up to `end` or what it ends with. One that `is_value` can have pipes.
    fn expression(&mut self, end: usize, with: End, is_value: bool) -> bool {
        if matches!(with, End::Parameter | End::Let) && !self.is_unfinished {
            if let Some(length) = end_of_statement(&self.source[self.pos..end], with) {
                return self.expression(self.pos + length, End::Nothing, is_value);
            }
            self.is_unfinished = true;
        }
        let code = &self.source[self.pos..end];
        let bytes = code.as_bytes();
        let (start, mut pos) = (self.pos, 0);
        // The brackets and template strings around the position.
        let mut open = Vec::new();
        // In a comment, or a regular expression without its end: up to the next line only the end counts.
        let mut is_ignored = false;
        while let Some(&byte) = bytes.get(pos).filter(|_| start + pos <= self.bar) {
            let next = bytes.get(pos + 1).copied();
            if open.last() == Some(&b'`') {
                match byte {
                    b'\\' => pos += 1,
                    b'$' if next == Some(b'{') => {
                        open.push(b'{');
                        pos += 1;
                    }
                    b'`' => {
                        open.pop();
                    }
                    _ => {}
                }
                pos += 1;
                continue;
            }
            let is_end = match with {
                End::Braces => byte == b'}' && next == Some(b'}'),
                End::BracesOrTag => byte == b'}' && next == Some(b'}') || is_tag(&bytes[pos..]),
                End::Comma => matches!(byte, b',' | b'{' | b'}') && open.is_empty(),
                End::Parameter | End::Let => match byte {
                    b';' | b')' | b'}' => open.is_empty(),
                    b'@' => true,
                    b'<' => is_after_unfinished(code, pos),
                    _ => false,
                },
                End::Nothing => false,
            };
            if is_end {
                break;
            }
            match byte {
                b'\n' => is_ignored = false,
                b'(' => open.push(byte),
                b')' => {
                    open.pop();
                }
                _ if is_ignored => {}
                b'"' | b'\'' => {
                    pos += 1;
                    while let Some(&own) = bytes.get(pos).filter(|own| **own != byte) {
                        if own == b'<'
                            && matches!(with, End::Parameter | End::Let | End::BracesOrTag)
                            && is_after_unfinished(code, pos)
                        {
                            break;
                        }
                        pos += if own == b'\\' { 2 } else { 1 };
                    }
                    if bytes.get(pos) == Some(&b'<') {
                        continue;
                    }
                }
                b'/' if next == Some(b'/') => is_ignored = true,
                b'/' => {
                    if let Some(end) = angular_pattern_end(code, pos) {
                        pos = end;
                        continue;
                    }
                    is_ignored = !is_after_value(&code[..pos], false);
                }
                b'[' | b'{' | b'`' => open.push(byte),
                b']' | b'}' => {
                    open.pop();
                }
                b'|' if next == Some(b'|') => pos += 1,
                b'|' if start + pos == self.bar => return true,
                _ => {}
            }
            pos += 1;
        }
        self.pos = (start + pos).min(end);
        if is_value {
            self.found.push(Span::new(start, self.pos));
        }
        false
    }
}

fn is_tag(text: &[u8]) -> bool {
    matches!(text, [b'<', b'a'..=b'z' | b'A'..=b'Z' | b'/' | b'!', ..])
}

/// Whether the `<` at `pos` is markup after something unfinished, and not a comparison: at the start of a line or a block.
fn is_after_unfinished(code: &str, pos: usize) -> bool {
    is_tag(&code.as_bytes()[pos..])
        && code[..pos].trim_end_matches([' ', '\t']).ends_with(['\n', '{'])
}
