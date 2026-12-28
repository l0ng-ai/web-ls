//! Parses a Vue component file: its blocks, and the elements of its template.

use memchr::memmem;

use crate::code::Span;

#[derive(Clone, Copy, Debug)]
pub struct Attribute {
    pub name: Span,
    /// Without the quotes.
    pub value: Option<Span>,
}

#[derive(Debug)]
pub struct Element {
    pub tag: Span,
    pub close_tag: Option<Span>,
    pub attributes: Vec<Attribute>,
    pub children: Vec<Node>,
    /// What is between the tags.
    pub content: Span,
}

impl Element {
    pub fn attribute(&self, source: &str, name: &str) -> Option<&Attribute> {
        self.attributes.iter().find(|attribute| attribute.name.text(source) == name)
    }

    pub fn value<'a>(&self, source: &'a str, name: &str) -> Option<&'a str> {
        Some(self.attribute(source, name)?.value?.text(source))
    }
}

#[derive(Debug)]
pub enum Node {
    Element(Element),
    /// `{{ expression }}`
    Interpolation(Span),
}

const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// The top-level blocks of the file, the template's with its elements.
pub fn parse(source: &str) -> Vec<Element> {
    let mut root = Vec::new();
    let mut open: Vec<Element> = Vec::new();
    let bytes = source.as_bytes();
    let mut pos = 0;
    // Whether text is part of the template, where it can have interpolations.
    while pos < bytes.len() {
        let Some(found) = memchr::memchr2(b'<', b'{', &bytes[pos..]) else {
            break;
        };
        let start = pos + found;
        let rest = &source[start..];
        if bytes[start] == b'{' {
            pos = start + 1;
            if rest.starts_with("{{")
                && let Some(parent) = open.last_mut()
            {
                let end = find(source, start + 2, "}}")
                    .unwrap_or_else(|| find(source, start + 2, "<").unwrap_or(source.len()));
                parent.children.push(Node::Interpolation(Span::new(start + 2, end)));
                pos = end;
            }
        } else if rest.starts_with("<!--") {
            pos = find(source, start + 4, "-->").map_or(source.len(), |end| end + 3);
        } else if rest.starts_with("</") {
            let end = name_end(bytes, start + 2);
            let tag = Span::new(start + 2, end);
            pos = find(source, end, ">").map_or(source.len(), |end| end + 1);
            // Elements left open end with the one that is closed; a closing tag without an element is ignored.
            if let Some(depth) = open.iter().rposition(|e| e.tag.text(source) == tag.text(source)) {
                while open.len() > depth {
                    let mut element = open.pop().unwrap();
                    if open.len() == depth {
                        element.close_tag = Some(tag);
                    }
                    element.content.end = start as u32;
                    add(&mut root, &mut open, element);
                }
            }
        } else if bytes.get(start + 1).is_some_and(u8::is_ascii_alphabetic) {
            let end = name_end(bytes, start + 1);
            let tag = Span::new(start + 1, end);
            let (attributes, end, self_closing) = parse_attributes(source, end);
            let mut element = Element {
                tag,
                close_tag: None,
                attributes,
                children: Vec::new(),
                content: Span::new(end, end),
            };
            pos = end;
            let name = tag.text(source);
            let is_raw = matches!(name, "script" | "style" | "textarea")
                // Any other top-level block, such as a template in another language, is opaque.
                || open.is_empty() && (name != "template" || element.attribute(source, "lang")
                    .and_then(|lang| lang.value)
                    .is_some_and(|lang| lang.text(source) != "html"));
            if self_closing || VOID_ELEMENTS.contains(&name) {
                add(&mut root, &mut open, element);
            } else if is_raw {
                let close = find(source, end, &format!("</{name}")).unwrap_or(source.len());
                element.content.end = close as u32;
                pos = find(source, close, ">").map_or(source.len(), |end| end + 1);
                add(&mut root, &mut open, element);
            } else {
                open.push(element);
            }
        } else {
            pos = start + 1;
        }
    }
    while let Some(mut element) = open.pop() {
        element.content.end = source.len() as u32;
        add(&mut root, &mut open, element);
    }
    root
}

fn add(root: &mut Vec<Element>, open: &mut [Element], element: Element) {
    match open.last_mut() {
        Some(parent) => parent.children.push(Node::Element(element)),
        None => root.push(element),
    }
}

fn name_end(bytes: &[u8], from: usize) -> usize {
    let is_end = |b: &u8| matches!(b, b'>' | b'/' | b'<') || b.is_ascii_whitespace();
    bytes[from..].iter().position(is_end).map_or(bytes.len(), |length| from + length)
}

fn find(source: &str, from: usize, needle: &str) -> Option<usize> {
    memmem::find(&source.as_bytes()[from..], needle.as_bytes()).map(|found| from + found)
}

/// The attributes from `pos`, the end of the tag, and whether it closes itself.
fn parse_attributes(source: &str, mut pos: usize) -> (Vec<Attribute>, usize, bool) {
    let bytes = source.as_bytes();
    let mut attributes = Vec::new();
    loop {
        while bytes.get(pos).is_some_and(u8::is_ascii_whitespace) {
            pos += 1;
        }
        match bytes.get(pos) {
            // At the next tag, this one is still being written.
            None | Some(b'<') => return (attributes, pos, false),
            Some(b'>') => return (attributes, pos + 1, false),
            Some(b'/') => {
                pos += 1;
                if bytes.get(pos) == Some(&b'>') {
                    return (attributes, pos + 1, true);
                }
                continue;
            }
            Some(_) => {}
        }
        let start = pos;
        // `:[key + 1]` may contain anything between its brackets.
        let mut brackets = 0_i32;
        while let Some(&byte) = bytes.get(pos) {
            match byte {
                b'[' => brackets += 1,
                b']' => brackets -= 1,
                b'=' | b'>' if brackets <= 0 && pos > start => break,
                b'/' if brackets <= 0 && bytes.get(pos + 1) == Some(&b'>') => break,
                b if b.is_ascii_whitespace() => break,
                _ => {}
            }
            pos += 1;
        }
        let name = Span::new(start, pos);
        let mut next = pos;
        while bytes.get(next).is_some_and(u8::is_ascii_whitespace) {
            next += 1;
        }
        let mut value = None;
        if bytes.get(next) == Some(&b'=') {
            next += 1;
            while bytes.get(next).is_some_and(u8::is_ascii_whitespace) {
                next += 1;
            }
            if let Some(&quote @ (b'"' | b'\'')) = bytes.get(next) {
                let end = memchr::memchr(quote, &bytes[next + 1..])
                    .map_or(bytes.len(), |length| next + 1 + length);
                value = Some(Span::new(next + 1, end));
                pos = (end + 1).min(bytes.len());
            } else {
                let is_end = |b: &u8| *b == b'>' || b.is_ascii_whitespace();
                let end = bytes[next..].iter().position(is_end).map_or(bytes.len(), |n| next + n);
                value = Some(Span::new(next, end));
                pos = end;
            }
        }
        attributes.push(Attribute { name, value });
    }
}
