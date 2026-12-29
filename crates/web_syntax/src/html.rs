//! Finds what markup shares with stylesheets: class and id attributes, and embedded styles. Works on HTML and on the
//! templates of Vue, Svelte and Astro files, whose own syntax it skips.

use memchr::memmem;

use crate::css::{self, Dialect};
use crate::{Fact, NameKind, Role, Span};

/// An embedded stylesheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleBlock {
    pub content: Span,
    pub dialect: Dialect,
    /// Vue `<style scoped>` and `<style module>`.
    pub scoped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub name: Span,
    /// Without the quotes.
    pub value: Option<Span>,
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub styles: Vec<StyleBlock>,
    /// Class attribute values, where class names can be completed.
    pub class_values: Vec<Span>,
    /// Names, those of embedded styles included.
    pub facts: Vec<Fact>,
    /// Specifiers the facts of embedded styles refer to.
    pub imports: Vec<Box<str>>,
}

pub fn parse(source: &str) -> Document {
    let mut document = Document::default();
    let bytes = source.as_bytes();
    let mut pos = 0;
    while let Some(found) = memchr::memchr(b'<', &bytes[pos..]) {
        let open = pos + found;
        if source[open..].starts_with("<!--") {
            pos = find(source, open + 4, "-->").map_or(source.len(), |end| end + 3);
            continue;
        }
        if !bytes.get(open + 1).is_some_and(u8::is_ascii_alphabetic) {
            pos = open + 1;
            continue;
        }
        let name_end =
            scan_while(bytes, open + 1, |b| !matches!(b, b'>' | b'/') && !b.is_ascii_whitespace());
        let tag = &source[open + 1..name_end];
        let (attributes, end, self_closing) = parse_attributes(source, name_end);
        pos = end;
        collect_attributes(source, &attributes, &mut document);

        // Raw text elements end at their closing tag, whatever they contain.
        let raw = tag.eq_ignore_ascii_case("style") || tag.eq_ignore_ascii_case("script");
        if raw && !self_closing {
            let close = find_closing_tag(source, pos, tag);
            if tag.eq_ignore_ascii_case("style") {
                add_style(source, Span::new(pos, close), &attributes, &mut document);
            }
            pos = close;
        }
    }
    document
}

fn add_style(source: &str, content: Span, attributes: &[Attribute], document: &mut Document) {
    let lang = attributes
        .iter()
        .find(|a| a.name.text(source) == "lang")
        .and_then(|a| a.value)
        .map_or("css", |value| value.text(source));
    let Some(dialect) = Dialect::from_extension(lang) else {
        return;
    };
    let scoped = attributes.iter().any(|a| matches!(a.name.text(source), "scoped" | "module"));
    document.styles.push(StyleBlock { content, dialect, scoped });
    let sheet = css::parse(content.text(source), dialect);
    let first_import = document.imports.len() as u32;
    document.imports.extend(sheet.imports.iter().map(|import| import.specifier.clone()));
    document.facts.extend(sheet.facts.into_iter().map(|fact| Fact {
        span: fact.span.shifted(content.start),
        import: fact.import.map(|i| i + first_import),
        ..fact
    }));
}

fn collect_attributes(source: &str, attributes: &[Attribute], document: &mut Document) {
    for attribute in attributes {
        let name = attribute.name.text(source);
        // Svelte `class:active={...}`
        if let Some(class) = name.strip_prefix("class:")
            && !class.is_empty()
        {
            document.facts.push(Fact {
                kind: NameKind::Class,
                role: Role::Use,
                span: Span {
                    start: attribute.name.end - class.len() as u32,
                    end: attribute.name.end,
                },
                name: class.into(),
                exact: true,
                import: None,
            });
            continue;
        }
        let Some(value) = attribute.value else {
            continue;
        };
        match name {
            "class" | "className" => {
                document.class_values.push(value);
                document.facts.extend(words(source, value).map(|(span, word)| Fact {
                    kind: NameKind::Class,
                    role: Role::Use,
                    span,
                    name: word.into(),
                    exact: true,
                    import: None,
                }));
            }
            "id" if is_plain_name(value.text(source)) => document.facts.push(Fact {
                kind: NameKind::Id,
                role: Role::Use,
                span: value,
                name: value.text(source).into(),
                exact: true,
                import: None,
            }),
            _ => {}
        }
    }
}

/// The whitespace-separated class names of an attribute value; a word with template syntax in it is not a name.
pub fn words(source: &str, value: Span) -> impl Iterator<Item = (Span, &str)> {
    let text = value.text(source);
    let mut depth = 0_i32;
    text.split_ascii_whitespace().filter_map(move |word| {
        let inside = depth > 0;
        depth += word.matches('{').count() as i32 - word.matches('}').count() as i32;
        if inside || !is_plain_name(word) {
            return None;
        }
        let start = value.start as usize + (word.as_ptr().addr() - text.as_ptr().addr());
        Some((Span::new(start, start + word.len()), word))
    })
}

fn is_plain_name(word: &str) -> bool {
    !word.is_empty()
        && !word.contains(['{', '}', '<', '>', '"', '\'', '`', '$', '='])
        && !word.contains(char::is_whitespace)
}

/// Parses attributes from `pos` to the end of the tag. Returns the offset after `>` and whether the tag was `/>`.
pub(crate) fn parse_attributes(source: &str, mut pos: usize) -> (Vec<Attribute>, usize, bool) {
    let bytes = source.as_bytes();
    let mut attributes = Vec::new();
    loop {
        pos = scan_while(bytes, pos, |b| b.is_ascii_whitespace());
        match bytes.get(pos) {
            Some(b'>') => return (attributes, pos + 1, false),
            // The end of the file, or an unclosed tag: the next one starts here.
            None | Some(b'<') => return (attributes, pos, false),
            Some(b'/') => {
                if bytes.get(pos + 1) == Some(&b'>') {
                    return (attributes, pos + 2, true);
                }
                pos += 1;
                continue;
            }
            // Svelte and Astro `{...spread}` or `{shorthand}`
            Some(b'{') => {
                pos = skip_braces(bytes, pos);
                continue;
            }
            Some(_) => {}
        }
        let start = pos;
        pos = scan_while(bytes, pos, |b| {
            !matches!(b, b'=' | b'>' | b'/' | b'<') && !b.is_ascii_whitespace()
        });
        if pos == start {
            pos += 1;
            continue;
        }
        let name = Span::new(start, pos);
        let equals = scan_while(bytes, pos, |b| b.is_ascii_whitespace());
        if bytes.get(equals) != Some(&b'=') {
            attributes.push(Attribute { name, value: None });
            continue;
        }
        pos = scan_while(bytes, equals + 1, |b| b.is_ascii_whitespace());
        let value = match bytes.get(pos) {
            Some(&quote @ (b'"' | b'\'')) => {
                let start = pos + 1;
                let end = memchr::memchr(quote, &bytes[start..]).map_or(bytes.len(), |i| start + i);
                pos = (end + 1).min(bytes.len());
                Some(Span::new(start, end))
            }
            Some(b'{') => {
                pos = skip_braces(bytes, pos);
                None
            }
            _ => {
                let start = pos;
                pos = scan_while(bytes, pos, |b| b != b'>' && !b.is_ascii_whitespace());
                Some(Span::new(start, pos))
            }
        };
        attributes.push(Attribute { name, value });
    }
}

/// The offset after the brace that closes the one at `pos`; strings and template literals are skipped.
pub(crate) fn skip_braces(bytes: &[u8], mut pos: usize) -> usize {
    let mut depth = 0;
    while let Some(&b) = bytes.get(pos) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return pos + 1;
                }
            }
            b'"' | b'\'' | b'`' => {
                pos += 1;
                while let Some(&c) = bytes.get(pos) {
                    if c == b'\\' {
                        pos += 1;
                    } else if c == b {
                        break;
                    }
                    pos += 1;
                }
            }
            _ => {}
        }
        pos += 1;
    }
    bytes.len()
}

fn scan_while(bytes: &[u8], from: usize, accept: impl Fn(u8) -> bool) -> usize {
    bytes[from.min(bytes.len())..]
        .iter()
        .position(|&b| !accept(b))
        .map_or(bytes.len(), |i| from + i)
}

pub(crate) fn find(source: &str, from: usize, needle: &str) -> Option<usize> {
    let from = from.min(source.len());
    memmem::find(&source.as_bytes()[from..], needle.as_bytes()).map(|i| from + i)
}

pub(crate) fn find_closing_tag(source: &str, from: usize, tag: &str) -> usize {
    let bytes = source.as_bytes();
    let mut pos = from;
    while let Some(close) = find(source, pos, "</") {
        let name = close + 2;
        if bytes.get(name..name + tag.len()).is_some_and(|n| n.eq_ignore_ascii_case(tag.as_bytes()))
        {
            return close;
        }
        pos = name;
    }
    source.len()
}
