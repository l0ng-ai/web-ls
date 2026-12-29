//! Diagnostics, navigation, rename and outline.

use std::fmt::Write as _;
use std::sync::Arc;

use tsrs_core::collections::OrderedMap;
use tsrs_ls::lsconv::file_name_to_document_uri;
use tsrs_lsproto::{self as lsproto, Error, ErrorCode};
use web_index::{FileKind, Occurrences, definition_source};
use web_syntax::css::{Dialect, NodeKind};
use web_syntax::markup::{self, Language, Place};
use web_syntax::{Fact, NameKind, Role, Span};

use crate::Workspace;
use crate::data;
use crate::document::{Document, Style};
use crate::{is_angular_template, items, structure, vocabulary};

/// Definitions shown when hovering a name that has many.
const MAX_HOVER_DEFINITIONS: usize = 3;

fn failed(message: impl Into<String>) -> Error {
    Error::wrap_code(ErrorCode::REQUEST_FAILED, Error::new(message))
}

fn markdown_hover(value: String, range: lsproto::Range) -> lsproto::Hover {
    lsproto::Hover {
        contents: lsproto::MarkupContentOrStringOrMarkedStringWithLanguageOrMarkedStrings {
            markup_content: Some(lsproto::MarkupContent {
                kind: lsproto::MarkupKind::MARKDOWN,
                value,
            }),
            ..Default::default()
        },
        range: Some(range),
        ..Default::default()
    }
}

impl Workspace {
    #[expect(clippy::unused_self, reason = "Every feature is a method of the workspace.")]
    pub(crate) fn diagnostics(
        &self,
        document: &Document,
    ) -> lsproto::RelatedFullDocumentDiagnosticReport {
        let items = document
            .styles()
            .iter()
            .flat_map(|style| {
                style.sheet.errors.iter().map(|error| lsproto::Diagnostic {
                    range: document.range(error.span.shifted(style.start)),
                    severity: Some(lsproto::DiagnosticSeverity::ERROR),
                    source: Some(language_id(style.dialect).to_string()),
                    message: lsproto::StringOrMarkupContent {
                        string: Some(error.message.to_string()),
                        ..Default::default()
                    },
                    ..Default::default()
                })
            })
            .collect();
        lsproto::RelatedFullDocumentDiagnosticReport { items, ..Default::default() }
    }

    /// The places a name at `position` is written, in files with a name of that scope.
    fn occurrences_at(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> Option<(Fact, Vec<Occurrences>)> {
        let (name, fact) = self.index.name_at(&document.path, document.offset(position))?;
        self.index.wait_until_scanned();
        Some((fact, self.index.occurrences(&name)))
    }

    fn locations(
        &self,
        occurrences: &[Occurrences],
        accept: impl Fn(&Fact) -> bool,
    ) -> Vec<lsproto::Location> {
        let mut locations = Vec::new();
        for file in occurrences {
            if !file.facts.iter().any(&accept) {
                continue;
            }
            if let Some(document) = self.document_with_text(&file.path, Arc::clone(&file.text)) {
                locations.extend(
                    file.facts
                        .iter()
                        .filter(|fact| accept(fact))
                        .map(|fact| document.location(fact.span)),
                );
            }
        }
        locations
    }

    pub(crate) fn definition(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> lsproto::DefinitionResponse {
        let offset = document.offset(position);
        let imported = document.style_at(offset).and_then(|style| {
            let import = style
                .sheet
                .imports
                .iter()
                .find(|import| import.span.shifted(style.start).touches(offset))?;
            self.index.resolve(&document.path, &import.specifier)
        });
        let locations = if let Some(path) = imported {
            vec![lsproto::Location {
                uri: file_name_to_document_uri(&path),
                range: lsproto::Range::default(),
            }]
        } else {
            self.occurrences_at(document, position).map_or_else(Vec::new, |(_, found)| {
                self.locations(&found, |fact| fact.role == Role::Definition)
            })
        };
        lsproto::DefinitionResponse { locations: Some(locations), ..Default::default() }
    }

    pub(crate) fn references(
        &self,
        document: &Document,
        position: lsproto::Position,
        include_definitions: bool,
    ) -> lsproto::ReferencesResponse {
        let locations =
            self.occurrences_at(document, position).map_or_else(Vec::new, |(_, found)| {
                self.locations(&found, |fact| include_definitions || fact.role == Role::Use)
            });
        lsproto::ReferencesResponse { locations: Some(locations) }
    }

    pub(crate) fn highlights(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> lsproto::DocumentHighlightResponse {
        if let Some(tags) = structure::tag_highlights(document, position) {
            return tags;
        }
        let highlights = self
            .index
            .name_at(&document.path, document.offset(position))
            .map_or_else(Vec::new, |(name, _)| self.index.occurrences(&name))
            .iter()
            .filter(|file| file.path == document.path)
            .flat_map(|file| &file.facts)
            .map(|fact| lsproto::DocumentHighlight {
                range: document.range(fact.span),
                ..Default::default()
            })
            .collect();
        lsproto::DocumentHighlightResponse { document_highlights: Some(highlights) }
    }

    pub(crate) fn hover(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> Option<lsproto::Hover> {
        let Some((fact, occurrences)) = self.occurrences_at(document, position) else {
            return self.language_hover(document, position);
        };
        let mut value = String::new();
        let definitions = occurrences.iter().flat_map(|file| {
            file.facts
                .iter()
                .filter(|fact| fact.role == Role::Definition)
                .map(move |fact| (file, fact))
        });
        for (file, definition) in definitions.take(MAX_HOVER_DEFINITIONS) {
            let kind = FileKind::from_path(&file.path)?;
            let Some(source) = definition_source(&file.text, kind, definition.span) else {
                continue;
            };
            let name = file.path.rsplit('/').next().unwrap_or_default();
            let _ = write!(value, "{name}\n```scss\n{source}\n```\n");
        }
        if value.is_empty() {
            return self.language_hover(document, position);
        }
        Some(markdown_hover(value, document.range(fact.span)))
    }

    /// What a name of CSS, HTML or the framework means, or the CSS of a utility class.
    fn language_hover(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> Option<lsproto::Hover> {
        let offset = document.offset(position);
        let (span, value) = match document.style_at(offset) {
            Some(style) => {
                let at = offset - style.start;
                let (span, key) = style_key(&style, at);
                (span.shifted(style.start), items::explain(&key))
            }
            None => self.markup_help(document, offset).unwrap_or_default(),
        };
        match value {
            Some(value) => Some(markdown_hover(value, document.range(span))),
            None => self.utility_hover(document, position),
        }
    }

    fn markup_help(&self, document: &Document, offset: u32) -> Option<(Span, Option<String>)> {
        let language = Language::from_path(&document.path)?;
        let text = &*document.text;
        let tree = markup::parse(text, language);
        let is_angular = language == Language::Html && is_angular_template(self, &document.path);
        Some(match tree.place(text, offset)? {
            Place::Tag(name) | Place::ClosingTag(name) => {
                let tag = name.text(text);
                let own = vocabulary::elements(language, is_angular)
                    .iter()
                    .find(|word| word.name == tag)
                    .map(vocabulary::Word::documentation);
                (name, own.or_else(|| items::explain(&format!("tag:{tag}"))))
            }
            Place::Attribute { element, name, .. } if !name.is_empty() => {
                let tag = tree.elements[element as usize].tag.text(text);
                let own = name.text(text);
                let block = vocabulary::block_attributes(language, tag)
                    .iter()
                    .find(|word| word.name == own)
                    .map(vocabulary::Word::documentation);
                let is_native = data::html().tag(tag).is_some();
                let plain = own.trim_start_matches(':');
                let help = block
                    .or_else(|| {
                        is_native.then(|| items::explain(&format!("attribute:{tag}:{plain}")))?
                    })
                    // The properties and events of a component are TypeScript's to explain.
                    .or_else(|| {
                        let is_bound = own.starts_with([':', '@']);
                        let is_known = language != Language::Html || is_angular;
                        (is_known && (is_native || !is_bound))
                            .then(|| items::explain(&format!("directive:{own}")))?
                    });
                (name, help)
            }
            _ => return None,
        })
    }

    /// The CSS of a Tailwind class.
    fn utility_hover(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> Option<lsproto::Hover> {
        let offset = document.offset(position) as usize;
        let is_end = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ';' | '{' | '}');
        let start = document.text[..offset].rfind(is_end).map_or(0, |i| i + 1);
        let end = document.text[offset..].find(is_end).map_or(document.text.len(), |n| offset + n);
        let span = Span::new(start, end);
        // A class attribute, a string of a script, or `@apply`.
        let is_class = match document.kind {
            FileKind::Script => self
                .index
                .name_at(&document.path, offset as u32)
                .is_some_and(|(name, _)| name.kind == NameKind::Class),
            FileKind::Markup | FileKind::Style(_) => match document.style_at(offset as u32) {
                Some(style) => {
                    let before = &style.source[..start - style.start as usize];
                    let statement =
                        before.rfind(['{', '}', ';']).map_or(before, |i| &before[i + 1..]);
                    statement.trim_start().starts_with("@apply")
                }
                None => web_syntax::html::parse(&document.text)
                    .class_values
                    .iter()
                    .any(|value| value.touches(offset as u32)),
            },
        };
        if !is_class || !self.uses_tailwind(&document.path) {
            return None;
        }
        let theme = self.index.defined_names(NameKind::CustomProperty, &document.path);
        let css = crate::tailwind::css_of(span.text(&document.text), &theme)?;
        Some(markdown_hover(format!("```css\n{css}```\n"), document.range(span)))
    }

    pub(crate) fn prepare_rename(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> lsproto::PrepareRenameResponse {
        let placeholder = self
            .index
            .name_at(&document.path, document.offset(position))
            .filter(|(_, fact)| fact.exact)
            .map(|(_, fact)| lsproto::PrepareRenamePlaceholder {
                range: document.range(fact.span),
                placeholder: fact.name.into(),
            });
        lsproto::PrepareRenameResponse {
            prepare_rename_placeholder: placeholder,
            ..Default::default()
        }
    }

    pub(crate) fn rename(
        &self,
        document: &Document,
        position: lsproto::Position,
        new_name: &str,
    ) -> Result<lsproto::RenameResponse, Error> {
        let Some((fact, occurrences)) = self.occurrences_at(document, position) else {
            return Err(failed("You cannot rename this element."));
        };
        let new_name = normalize_name(fact.kind, &fact.name, new_name)
            .ok_or_else(|| failed(format!("'{new_name}' is not a valid name.")))?;
        if let Some(file) = occurrences.iter().find(|file| file.facts.iter().any(|f| !f.exact)) {
            return Err(failed(format!(
                "'{}' is put together from parts in {} and cannot be renamed.",
                fact.name, file.path
            )));
        }
        let mut changes = OrderedMap::default();
        for file in &occurrences {
            let Some(target) = self.document_with_text(&file.path, Arc::clone(&file.text)) else {
                continue;
            };
            let edits = file
                .facts
                .iter()
                .map(|fact| {
                    let (span, text) = replacement(&target, fact, &new_name);
                    lsproto::TextEdit { range: target.range(span), new_text: text }
                })
                .collect();
            changes.insert(target.uri(), edits);
        }
        Ok(lsproto::RenameResponse {
            workspace_edit: Some(lsproto::WorkspaceEdit {
                changes: Some(changes),
                ..Default::default()
            }),
        })
    }

    #[expect(clippy::unused_self, reason = "Every feature is a method of the workspace.")]
    pub(crate) fn symbols(&self, document: &Document) -> lsproto::DocumentSymbolResponse {
        let is_html = Language::from_path(&document.path) == Some(Language::Html);
        let mut symbols = if is_html { structure::element_symbols(document) } else { Vec::new() };
        symbols.extend(document.styles().iter().flat_map(|style| outline(document, style)));
        lsproto::DocumentSymbolResponse { document_symbols: Some(symbols), ..Default::default() }
    }

    #[expect(clippy::unused_self, reason = "Every feature is a method of the workspace.")]
    pub(crate) fn folding_ranges(&self, document: &Document) -> Vec<lsproto::FoldingRange> {
        let styles = document.styles();
        let styles = styles.iter().flat_map(|style| {
            style.sheet.nodes.iter().filter_map(|node| {
                let range = document.range(node.body?.shifted(style.start));
                // The line of the closing brace stays visible.
                (range.end.line > range.start.line + 1).then(|| lsproto::FoldingRange {
                    start_line: range.start.line,
                    end_line: range.end.line - 1,
                    ..Default::default()
                })
            })
        });
        structure::markup_folding(document).into_iter().chain(styles).collect()
    }
}

pub fn language_id(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Css => "css",
        Dialect::Scss => "scss",
        Dialect::Less => "less",
    }
}

/// The name at an offset of the style, with the key of its description.
fn style_key(style: &Style, offset: u32) -> (Span, String) {
    let source = style.source;
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    let start = source[..offset as usize].trim_end_matches(is_word).len();
    let rest = &source[offset as usize..];
    let end = offset as usize + rest.find(|c| !is_word(c)).unwrap_or(rest.len());
    let word = Span::new(start, end);
    let name = word.text(source);
    let before = &source[..start];
    let node = style.sheet.nodes.iter().rev().find(|node| {
        node.name.touches(offset)
            || node.kind == NodeKind::Declaration && node.value.touches(offset)
    });
    let key = match node {
        Some(node) if node.kind == NodeKind::Declaration => {
            let property = node.name.text(source);
            if node.name.touches(offset) {
                return (node.name, format!("property:{property}"));
            }
            let call = if source[end..].starts_with('(') { "()" } else { "" };
            format!("value:{property}:{name}{call}")
        }
        _ if before.ends_with('@') => {
            return (Span::new(start - 1, end), format!("at:{name}"));
        }
        _ if before.ends_with("::") => format!("element:{name}"),
        _ if before.ends_with(':') => {
            let call = if source[end..].starts_with('(') { "()" } else { "" };
            format!("class:{name}{call}")
        }
        Some(node) if node.kind == NodeKind::Rule && !before.ends_with(['.', '#', '$', '%']) => {
            format!("tag:{name}")
        }
        _ => String::from(":"),
    };
    (word, key)
}

/// Rules, at-rules and definitions; ordinary declarations would drown them.
fn outline(document: &Document, style: &Style) -> Vec<lsproto::DocumentSymbol> {
    let nodes = &style.sheet.nodes;
    let mut children: Vec<Vec<lsproto::DocumentSymbol>> = vec![Vec::new(); nodes.len()];
    let mut roots = Vec::new();
    // Children come after their parents.
    for (i, node) in nodes.iter().enumerate().rev() {
        let mut own = std::mem::take(&mut children[i]);
        own.reverse();
        let name = node.name.text(style.source);
        let (name, kind) = match node.kind {
            NodeKind::Rule => (single_line(name), lsproto::SymbolKind::CLASS),
            NodeKind::AtRule if node.body.is_some() => (
                single_line(&format!("{name} {}", node.value.text(style.source))),
                match name {
                    "@mixin" | "@function" => lsproto::SymbolKind::FUNCTION,
                    _ => lsproto::SymbolKind::NAMESPACE,
                },
            ),
            NodeKind::Declaration
                if name.starts_with(['-', '$', '@']) && !node.value.is_empty() =>
            {
                (name.to_string(), lsproto::SymbolKind::VARIABLE)
            }
            _ => continue,
        };
        // Clients reject a symbol without a name.
        if name.is_empty() {
            continue;
        }
        let symbol = lsproto::DocumentSymbol {
            name,
            kind,
            range: document.range(node.range.shifted(style.start)),
            selection_range: document.range(node.name.shifted(style.start)),
            children: (!own.is_empty()).then_some(own),
            ..Default::default()
        };
        match node.parent {
            Some(parent) => children[parent as usize].push(symbol),
            None => roots.push(symbol),
        }
    }
    roots.reverse();
    roots
}

fn single_line(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// The new name in the form the index stores: with the sigil of a variable, without that of a class. None if it is
/// not a name.
fn normalize_name(kind: NameKind, old_name: &str, new_name: &str) -> Option<String> {
    let new_name = new_name.trim();
    let (prefix, name) = match kind {
        NameKind::Class => ("", new_name.strip_prefix('.').unwrap_or(new_name)),
        NameKind::Id => ("", new_name.strip_prefix('#').unwrap_or(new_name)),
        NameKind::Placeholder => ("", new_name.strip_prefix('%').unwrap_or(new_name)),
        NameKind::CustomProperty => ("--", new_name.strip_prefix("--").unwrap_or(new_name)),
        NameKind::Variable => {
            let sigil = &old_name[..1];
            (sigil, new_name.strip_prefix(sigil).unwrap_or(new_name))
        }
        NameKind::Mixin | NameKind::Function | NameKind::Keyframes => ("", new_name),
    };
    let valid = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii());
    valid.then(|| format!("{prefix}{name}"))
}

/// The edit that renames one occurrence. A name with a dash is not a JavaScript identifier, so a script that uses the
/// name as one gets a string: `styles.a` -> `styles["a-b"]`.
fn replacement(document: &Document, fact: &Fact, new_name: &str) -> (Span, String) {
    let text = &document.text;
    if document.kind != FileKind::Script || !new_name.contains('-') {
        return (fact.span, new_name.to_string());
    }
    let before = text[..fact.span.start as usize].trim_end();
    let after = text[fact.span.end as usize..].trim_start();
    if fact.import.is_some() && before.ends_with('.') {
        let dot = before.len() - 1;
        // `styles?.a` -> `styles?.["a-b"]`
        let start = if before.ends_with("?.") { before.len() } else { dot };
        return (Span::new(start, fact.span.end as usize), format!("[\"{new_name}\"]"));
    }
    if before.ends_with(['{', ',']) && after.starts_with(':') {
        return (fact.span, format!("\"{new_name}\""));
    }
    (fact.span, new_name.to_string())
}
