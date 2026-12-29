//! The elements of HTML and of the templates of Vue, Svelte, Astro and Angular, and what an offset in one is in.

use crate::Span;
use crate::html::{Attribute, find, find_closing_tag, parse_attributes, skip_braces};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Html,
    Vue,
    Svelte,
    Astro,
}

impl Language {
    pub fn from_path(path: &str) -> Option<Language> {
        match path.rsplit_once('.')?.1 {
            "html" | "htm" => Some(Language::Html),
            "vue" => Some(Language::Vue),
            "svelte" => Some(Language::Svelte),
            "astro" => Some(Language::Astro),
            _ => None,
        }
    }
}

const VOID: &str = " area base br col embed hr img input link meta param source track wbr ";

pub fn is_void(tag: &str) -> bool {
    VOID.split_ascii_whitespace().any(|name| name.eq_ignore_ascii_case(tag))
}

#[derive(Clone, Debug)]
pub struct Element {
    /// The name in the opening tag.
    pub tag: Span,
    /// The name in the closing tag.
    pub close: Option<Span>,
    /// The opening tag with its brackets.
    pub open: Span,
    pub is_self_closing: bool,
    /// The index of the element around it.
    pub parent: Option<u32>,
    pub attributes: Vec<Attribute>,
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    /// In source order.
    pub elements: Vec<Element>,
    pub comments: Vec<Span>,
    /// Scripts, styles, expressions and comments, where `<` starts no element.
    opaque: Vec<Span>,
}

/// What can be written at an offset, and the part of it that is already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Tag(Span),
    /// After `</`.
    ClosingTag(Span),
    Attribute {
        element: u32,
        name: Span,
        has_value: bool,
    },
    /// In the quotes of an attribute, or where an unquoted value is.
    Value {
        element: u32,
        attribute: u32,
        value: Span,
    },
    /// Between tags; the word before the offset.
    Text(Span),
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':')
}

/// Whether the offset is in braces that opened after the last tag.
pub fn is_in_expression(source: &str, offset: usize) -> bool {
    let before = &source[..offset];
    let text = &before[before.rfind(['<', '>']).map_or(0, |at| at + 1)..];
    text.rfind('{').is_some_and(|open| !text[open..].contains('}'))
}

pub fn parse(source: &str, language: Language) -> Tree {
    let bytes = source.as_bytes();
    let mut tree = Tree::default();
    let mut open: Vec<u32> = Vec::new();
    let mut pos = 0;
    if language == Language::Astro && source.starts_with("---") {
        let end = find(source, 3, "\n---").map_or(source.len(), |end| end + 4);
        tree.opaque.push(Span::new(0, end));
        pos = end;
    }
    while pos < source.len() {
        let Some(found) = memchr::memchr2(b'<', b'{', &bytes[pos..]) else {
            break;
        };
        let start = pos + found;
        let rest = &source[start..];
        if bytes[start] == b'{' {
            // `{{ a < b }}`. The braces of Svelte and Astro can have elements in them.
            pos = start + 1;
            if rest.starts_with("{{") && matches!(language, Language::Vue | Language::Html) {
                pos = find(source, start + 2, "}}").map_or(source.len(), |end| end + 2);
                tree.opaque.push(Span::new(start + 1, pos.saturating_sub(1)));
            }
            continue;
        }
        if rest.starts_with("<!--") {
            pos = find(source, start + 4, "-->").map_or(source.len(), |end| end + 3);
            tree.comments.push(Span::new(start, pos));
            tree.opaque.push(Span::new(start + 1, pos - usize::from(rest.contains("-->"))));
            continue;
        }
        let is_closing = rest[1..].starts_with('/');
        let name_start = start + 1 + usize::from(is_closing);
        let name = &source[name_start..];
        let length = name.find(|c| !is_name(c)).unwrap_or(name.len());
        let tag = Span::new(name_start, name_start + length);
        // `a<b`, a comparison or a type argument.
        let is_operator = !is_closing
            && matches!(language, Language::Svelte | Language::Astro)
            && is_in_expression(source, start)
            && source[..start].ends_with(|c: char| c.is_alphanumeric() || matches!(c, ')' | ']'));
        if !name.starts_with(|c: char| c.is_ascii_alphabetic()) || is_operator {
            pos = start + 1;
            continue;
        }
        if is_closing {
            pos = name_start + length;
            let name = tag.text(source);
            if let Some(depth) =
                open.iter().rposition(|&i| tree.elements[i as usize].tag.text(source) == name)
            {
                tree.elements[open[depth] as usize].close = Some(tag);
                open.truncate(depth);
            }
            continue;
        }
        let (attributes, end, is_self_closing) = parse_attributes(source, name_start + length);
        let name = tag.text(source);
        let index = tree.elements.len() as u32;
        tree.elements.push(Element {
            tag,
            close: None,
            open: Span::new(start, end),
            is_self_closing,
            parent: open.last().copied(),
            attributes,
        });
        pos = end;
        // A tag that is still being written has no content.
        let is_complete = source[..end].ends_with('>');
        if is_self_closing || !is_complete || is_void(name) {
            continue;
        }
        let is_raw = ["script", "style", "textarea", "title"]
            .iter()
            .any(|raw| name.eq_ignore_ascii_case(raw));
        if is_raw {
            let close = find_closing_tag(source, end, name);
            tree.opaque.push(Span::new(end, close));
            if close < source.len() {
                tree.elements[index as usize].close =
                    Some(Span::new(close + 2, close + 2 + name.len()));
            }
            pos = (close + 2).min(source.len());
        } else {
            open.push(index);
        }
    }
    tree
}

impl Tree {
    pub fn is_opaque(&self, offset: u32) -> bool {
        self.opaque.iter().any(|span| span.touches(offset))
    }

    /// The element whose opening tag has the offset between its brackets.
    fn opening_tag_at(&self, source: &str, offset: u32) -> Option<u32> {
        let index = self.elements.partition_point(|element| element.open.start < offset);
        let element = &self.elements[index.checked_sub(1)?];
        let is_complete = element.open.text(source).ends_with('>');
        let is_inside = offset < element.open.end || !is_complete && offset <= element.open.end;
        is_inside.then_some(index as u32 - 1)
    }

    pub fn place(&self, source: &str, offset: u32) -> Option<Place> {
        let at = offset as usize;
        if self.is_opaque(offset) {
            return None;
        }
        let before = &source[..at];
        let start = before.trim_end_matches(is_name).len();
        let length = source[at..].find(|c| !is_name(c)).unwrap_or(source.len() - at);
        let word = Span::new(start, at + length);
        if before[..start].ends_with("</") {
            return Some(Place::ClosingTag(word));
        }
        let element = self.opening_tag_at(source, offset);
        // In a tag, `<` is a part of a value.
        let is_tag = before[..start].ends_with('<')
            && element.is_none_or(|i| self.elements[i as usize].tag.start == start as u32);
        if is_tag {
            return Some(Place::Tag(word));
        }
        let Some(element) = element else {
            let word = before.trim_end_matches(|c: char| {
                c.is_alphanumeric() || matches!(c, '#' | '@' | ':' | '/' | '&' | '!')
            });
            return Some(Place::Text(Span::new(word.len(), at)));
        };
        for (i, attribute) in self.elements[element as usize].attributes.iter().enumerate() {
            if attribute.name.touches(offset) {
                let has_value = source[attribute.name.end as usize..].trim_start().starts_with('=');
                return Some(Place::Attribute { element, name: attribute.name, has_value });
            }
            if let Some(value) = attribute.value.filter(|value| value.touches(offset)) {
                return Some(Place::Value { element, attribute: i as u32, value });
            }
        }
        // Otherwise an expression in braces, or a quote.
        let is_space = before.ends_with(char::is_whitespace);
        let is_free = self.elements[element as usize]
            .attributes
            .iter()
            .all(|attribute| attribute.name.end < offset || attribute.name.start > offset);
        (is_space && is_free && !self.is_in_braces(source, element, offset))
            .then(|| Place::Attribute { element, name: Span::new(at, at), has_value: false })
    }

    fn is_in_braces(&self, source: &str, element: u32, offset: u32) -> bool {
        let element = &self.elements[element as usize];
        let bytes = source.as_bytes();
        let mut pos = element.tag.end as usize;
        while pos < offset as usize {
            match bytes[pos] {
                b'{' => {
                    pos = skip_braces(bytes, pos);
                    if pos > offset as usize {
                        return true;
                    }
                }
                quote @ (b'"' | b'\'') => {
                    pos = memchr::memchr(quote, &bytes[pos + 1..])
                        .map_or(bytes.len(), |n| pos + n + 2);
                    if pos > offset as usize {
                        return true;
                    }
                }
                _ => pos += 1,
            }
        }
        false
    }

    /// The elements around the offset, the innermost first.
    pub fn ancestors(&self, offset: u32) -> impl Iterator<Item = &Element> {
        let last = self
            .elements
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, element)| {
                element.open.end <= offset
                    && !element.is_self_closing
                    && element.close.is_none_or(|close| close.start > offset)
            })
            .map(|(i, _)| i as u32)
            .find(|&i| self.contains_offset(i, offset));
        std::iter::successors(last, |&i| self.elements[i as usize].parent)
            .map(|i| &self.elements[i as usize])
    }

    /// Whether the element is still open at the offset: one that is never closed ends with the element around it.
    fn contains_offset(&self, index: u32, offset: u32) -> bool {
        let mut parent = Some(index);
        while let Some(i) = parent {
            let element = &self.elements[i as usize];
            if element.close.is_some_and(|close| close.start <= offset) {
                return false;
            }
            parent = element.parent;
        }
        true
    }

    /// Whether the element needs a closing tag. A new element takes the one of an outer element with its name.
    fn is_unclosed(&self, source: &str, element: &Element) -> bool {
        let name = element.tag.text(source);
        let mut current = Some(element);
        while let Some(element) = current {
            if element.tag.text(source) == name && element.close.is_none() {
                return true;
            }
            current = element.parent.map(|i| &self.elements[i as usize]);
        }
        false
    }

    /// The name for the closing tag to add after the `>` before the offset.
    pub fn closing_tag_after<'a>(&self, source: &'a str, offset: u32) -> Option<&'a str> {
        let element = self.elements.iter().find(|element| element.open.end == offset)?;
        let tag = element.tag.text(source);
        (source[..offset as usize].ends_with('>')
            && !element.is_self_closing
            && !is_void(tag)
            && self.is_unclosed(source, element))
        .then_some(tag)
    }

    /// The name that a closing tag at the offset should have.
    pub fn open_tag_at<'a>(&self, source: &'a str, offset: u32) -> Option<&'a str> {
        self.ancestors(offset)
            .find(|element| !is_void(element.tag.text(source)) && self.is_unclosed(source, element))
            .map(|element| element.tag.text(source))
    }

    /// The names of the opening and closing tag, if the offset is in one of them.
    pub fn tag_pair_at(&self, source: &str, offset: u32) -> Option<[Span; 2]> {
        self.elements.iter().find_map(|element| {
            let pair = [element.tag, element.close?];
            let is_same = pair[0].text(source) == pair[1].text(source);
            (is_same && pair.iter().any(|name| name.touches(offset))).then_some(pair)
        })
    }
}
