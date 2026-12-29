//! What follows from the structure of the text alone: closing tags, tag pairs, folding, selection and links.

use tsrs_core::json::JsonMap;
use tsrs_ls::lsconv::file_name_to_document_uri;
use tsrs_lsproto::{self as lsproto, InsertTextFormat, Json, Value};
use web_syntax::Span;
use web_syntax::markup::{self, Element, Language, Place, Tree};

use crate::Workspace;
use crate::document::Document;
use crate::paths::use_of_attribute;

fn tree_of(document: &Document) -> Option<Tree> {
    Some(markup::parse(&document.text, Language::from_path(&document.path)?))
}

/// The element with its closing tag.
fn span_of(text: &str, element: &Element) -> Span {
    let end = element.close.map_or(element.open.end, |close| {
        let rest = &text[close.end as usize..];
        close.end + rest.find('>').map_or(0, |end| end as u32 + 1)
    });
    Span { start: element.open.start, end }
}

/// The content of the element.
fn content_of(element: &Element) -> Option<Span> {
    Some(Span { start: element.open.end, end: element.close?.start - 2 })
}

/// What to insert after `character` was typed.
pub fn auto_insert(
    document: &Document,
    position: lsproto::Position,
    character: &str,
) -> Option<lsproto::VSOnAutoInsertResponse> {
    let language = Language::from_path(&document.path)?;
    let text = &*document.text;
    let offset = document.offset(position);
    let before = &text[..offset as usize];
    let insert = match character {
        ">" => format!("$0</{}>", tree_of(document)?.closing_tag_after(text, offset)?),
        "/" if before.ends_with("</") => {
            let tree = tree_of(document)?;
            let is_free = !text[offset as usize..].starts_with(|c: char| c.is_alphanumeric());
            let is_tag = matches!(tree.place(text, offset), Some(Place::ClosingTag(_)));
            format!("{}>$0", tree.open_tag_at(text, offset).filter(|_| is_tag && is_free)?)
        }
        "=" if matches!(language, Language::Html | Language::Vue) => {
            let tree = tree_of(document)?;
            let is_written = text[offset as usize..].starts_with(['"', '\'', '{']);
            let place = tree.place(text, offset - 1)?;
            let is_name = matches!(place, Place::Attribute { name, .. } if name.end == offset - 1);
            (is_name && !is_written && !tree.is_opaque(offset)).then(|| "\"$0\"".to_string())?
        }
        _ => return None,
    };
    Some(lsproto::VSOnAutoInsertResponse {
        vs_on_auto_insert_response_item: Some(lsproto::VSOnAutoInsertResponseItem {
            vs_text_edit_format: InsertTextFormat::SNIPPET,
            vs_text_edit: lsproto::TextEdit {
                range: document.range(Span { start: offset, end: offset }),
                new_text: insert,
            },
        }),
    })
}

/// The names of a tag pair, to edit both at once.
pub fn linked_ranges(
    document: &Document,
    position: lsproto::Position,
) -> Option<lsproto::LinkedEditingRangeResponse> {
    let pair = tree_of(document)?.tag_pair_at(&document.text, document.offset(position))?;
    Some(lsproto::LinkedEditingRangeResponse {
        linked_editing_ranges: Some(lsproto::LinkedEditingRanges {
            ranges: pair.iter().map(|name| document.range(*name)).collect(),
            word_pattern: Some("[A-Za-z][-\\w.:]*".to_string()),
        }),
    })
}

/// The names of the tag pair at the position.
pub fn tag_highlights(
    document: &Document,
    position: lsproto::Position,
) -> Option<lsproto::DocumentHighlightResponse> {
    let pair = tree_of(document)?.tag_pair_at(&document.text, document.offset(position))?;
    let highlights = pair
        .iter()
        .map(|name| lsproto::DocumentHighlight {
            range: document.range(*name),
            ..Default::default()
        })
        .collect();
    Some(lsproto::DocumentHighlightResponse { document_highlights: Some(highlights) })
}

/// The folding ranges of the elements and comments; those of embedded styles are `Workspace::folding_ranges`'s.
pub fn markup_folding(document: &Document) -> Vec<lsproto::FoldingRange> {
    let Some(tree) = tree_of(document) else {
        return Vec::new();
    };
    let elements = tree.elements.iter().filter_map(|element| {
        let range = document.range(content_of(element)?);
        // The line of the closing tag stays visible.
        (range.end.line > range.start.line + 1).then(|| lsproto::FoldingRange {
            start_line: range.start.line,
            end_line: range.end.line - 1,
            ..Default::default()
        })
    });
    let comments = tree.comments.iter().filter_map(|comment| {
        let range = document.range(*comment);
        (range.end.line > range.start.line).then(|| lsproto::FoldingRange {
            start_line: range.start.line,
            end_line: range.end.line,
            kind: Some(lsproto::FoldingRangeKind::COMMENT),
            ..Default::default()
        })
    });
    elements.chain(comments).collect()
}

/// The larger and larger things around an offset.
fn enclosing(document: &Document, offset: u32) -> Vec<Span> {
    let text = &*document.text;
    let mut spans = vec![Span::new(0, text.len())];
    if let Some(tree) = tree_of(document) {
        for element in &tree.elements {
            spans.push(span_of(text, element));
            spans.extend(content_of(element));
            spans.extend([element.open, element.tag]);
            spans.extend(element.close);
            for attribute in &element.attributes {
                let end = attribute.value.map_or(attribute.name.end, |value| {
                    let is_quoted = text[value.end as usize..].starts_with(['"', '\'']);
                    value.end + u32::from(is_quoted)
                });
                spans.push(Span { start: attribute.name.start, end });
                spans.push(attribute.name);
                spans.extend(attribute.value);
            }
        }
        spans.extend(&tree.comments);
    }
    if let Some(style) = document.style_at(offset) {
        for node in &style.sheet.nodes {
            let own = [Some(node.range), Some(node.name), Some(node.value), node.body];
            spans.extend(own.into_iter().flatten().map(|span| span.shifted(style.start)));
        }
    }
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    let start = text[..offset as usize].trim_end_matches(is_word).len();
    let rest = &text[offset as usize..];
    let length = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
    spans.push(Span::new(start, offset as usize + length));
    spans.retain(|span| !span.is_empty() && span.touches(offset));
    spans.sort_by_key(|span| std::cmp::Reverse(span.end - span.start));
    spans.dedup();
    // A chain: each is in the one before.
    let mut chain: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        if chain.last().is_none_or(|outer| outer.start <= span.start && span.end <= outer.end) {
            chain.push(span);
        }
    }
    chain
}

pub fn selection_ranges(
    document: &Document,
    positions: &[lsproto::Position],
) -> lsproto::SelectionRangeResponse {
    let ranges = positions
        .iter()
        .map(|position| {
            let offset = document.offset(*position);
            let mut result: Option<lsproto::SelectionRange> = None;
            for span in enclosing(document, offset) {
                let parent = result.take().map(Box::new);
                result = Some(lsproto::SelectionRange { range: document.range(span), parent });
            }
            result.unwrap_or_default()
        })
        .collect();
    lsproto::SelectionRangeResponse { selection_ranges: Some(ranges) }
}

/// Whether a position of a component file is one of markup or styles, and not of its script.
pub fn is_in_markup(document: &Document, positions: &[lsproto::Position]) -> bool {
    let Some(tree) = tree_of(document) else {
        return false;
    };
    positions.iter().all(|position| {
        let offset = document.offset(*position);
        document.style_at(offset).is_some()
            || !tree.is_opaque(offset) && !markup::is_in_expression(&document.text, offset as usize)
    })
}

pub fn element_symbols(document: &Document) -> Vec<lsproto::DocumentSymbol> {
    let Some(tree) = tree_of(document) else {
        return Vec::new();
    };
    let text = &*document.text;
    let mut children: Vec<Vec<lsproto::DocumentSymbol>> = vec![Vec::new(); tree.elements.len()];
    let mut roots = Vec::new();
    // Children come after their parents.
    for (i, element) in tree.elements.iter().enumerate().rev() {
        let mut own = std::mem::take(&mut children[i]);
        own.reverse();
        let mut name = element.tag.text(text).to_string();
        for attribute in &element.attributes {
            let Some(value) = attribute.value.map(|value| value.text(text)) else {
                continue;
            };
            match attribute.name.text(text) {
                "id" => name.insert_str(element.tag.text(text).len(), &format!("#{value}")),
                "class" => {
                    for class in value.split_ascii_whitespace().take(3) {
                        name.push('.');
                        name.push_str(class);
                    }
                }
                _ => {}
            }
        }
        let symbol = lsproto::DocumentSymbol {
            name,
            kind: lsproto::SymbolKind::FIELD,
            range: document.range(span_of(text, element)),
            selection_range: document.range(element.tag),
            children: (!own.is_empty()).then_some(own),
            ..Default::default()
        };
        match element.parent {
            Some(parent) => children[parent as usize].push(symbol),
            None => roots.push(symbol),
        }
    }
    roots.reverse();
    roots
}

impl Workspace {
    /// The files that the document names, as links.
    pub(crate) fn links(&self, document: &Document) -> Value {
        let text = &*document.text;
        let mut found: Vec<(Span, String)> = Vec::new();
        if let Some(tree) = tree_of(document) {
            for element in &tree.elements {
                let tag = element.tag.text(text);
                for attribute in &element.attributes {
                    if let Some(value) = attribute.value
                        && use_of_attribute(tag, attribute.name.text(text)).is_some()
                        && let Some(file) = self.file_at(document, value.text(text))
                    {
                        found.push((value, file));
                    }
                }
            }
        }
        for style in document.styles() {
            for import in &style.sheet.imports {
                if let Some(file) = self.index.resolve(&document.path, &import.specifier) {
                    found.push((import.span.shifted(style.start), file.to_string()));
                }
            }
            for (at, _) in style.source.match_indices("url(") {
                let rest = &style.source[at + 4..];
                let inner = rest.split(')').next().unwrap_or_default();
                let path = inner.trim().trim_matches(['"', '\'']);
                let start = at + 4 + inner.find(path).unwrap_or(0);
                if let Some(file) = self.file_at(document, path) {
                    let span = Span::new(start, start + path.len());
                    found.push((span.shifted(style.start), file));
                }
            }
        }
        let links = found.into_iter().map(|(span, file)| {
            let mut link = JsonMap::default();
            link.insert("range".to_string(), document.range(span).to_json());
            link.insert("target".to_string(), Value::String(file_name_to_document_uri(&file).0));
            Value::Object(link)
        });
        Value::Array(links.collect())
    }
}
