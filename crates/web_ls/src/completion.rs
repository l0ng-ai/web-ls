//! Completion of the names that files share, and which part of a document completes how.

use tsrs_ast::{self as ast, Kind, SourceFile};
use tsrs_core::P;
use tsrs_lsproto::{self as lsproto, CompletionItemKind};
use web_index::{FileKind, css_module_binding};
use web_syntax::{NameKind, Role, Span};

use crate::Workspace;
use crate::document::Document;
use crate::items::Items;
use crate::project::Project;
use crate::tailwind;

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

/// Where the word that ends at `offset` starts.
pub fn word_start(text: &str, offset: u32) -> u32 {
    let before = &text[..offset as usize];
    before.trim_end_matches(is_word).len() as u32
}

impl Workspace {
    pub(crate) fn items(&self, document: &Document, start: u32, end: u32) -> Items {
        Items {
            range: document.range(Span { start, end }),
            is_incomplete: false,
            snippets: self.snippets,
            list: Vec::new(),
        }
    }

    /// `trigger` is the character that asked for it, if the user did not.
    pub(crate) fn completion(
        &self,
        document: &Document,
        position: lsproto::Position,
        trigger: Option<&str>,
        project: Option<&Project>,
    ) -> Result<Items, lsproto::Error> {
        let offset = document.offset(position);
        let is_space = trigger == Some(" ");
        if let Some(style) = document.style_at(offset) {
            // A space asks only for the value of a declaration: `color: `.
            let before = &style.source[..(offset - style.start) as usize];
            if is_space && !before.trim_end().ends_with(':') {
                return Ok(self.items(document, offset, offset));
            }
            return Ok(self.style_completion(document, &style, offset, false));
        }
        if document.kind == FileKind::Markup {
            return self.markup_completion(document, offset, is_space, project);
        }
        Ok(self.items(document, offset, offset))
    }

    pub(crate) fn class_names(&self, document: &Document, offset: u32) -> Items {
        // Utility names such as `md:hover:flex` and `w-1/2` are one word.
        let before = &document.text[..offset as usize];
        let start = before
            .rfind(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`'))
            .map_or(0, |i| i as u32 + 1);
        let mut items = self.items(document, start, offset);
        for name in self.index.defined_names(NameKind::Class, &document.path) {
            items.add(name, CompletionItemKind::CLASS);
        }
        if self.uses_tailwind(&document.path) {
            items.is_incomplete = true;
            let theme = self.index.defined_names(NameKind::CustomProperty, &document.path);
            let typed = &document.text[start as usize..offset as usize];
            for utility in tailwind::complete(typed, &theme) {
                let kind = if utility.css.contains("var(--color-") {
                    CompletionItemKind::COLOR
                } else {
                    CompletionItemKind::CONSTANT
                };
                let added = items.add(utility.name, kind);
                if !utility.css.is_empty() {
                    added.detail(utility.css);
                }
            }
        }
        items
    }

    /// Class names in a `className` value, and those of a CSS Module after `styles.`. None elsewhere.
    pub(crate) fn script_completion(
        &self,
        document: &Document,
        file: P<SourceFile>,
        position: lsproto::Position,
    ) -> Option<lsproto::CompletionResponse> {
        let offset = document.offset(position);
        // The tree and the document can be different versions while the user types; TypeScript answers then.
        if file.text() != &*document.text {
            return None;
        }
        let start = word_start(&document.text, offset);
        let before = &document.text[..start as usize];
        if let Some(object) = before.strip_suffix('.') {
            let object = object.strip_suffix('?').unwrap_or(object);
            let name = &object[object.trim_end_matches(|c: char| is_word(c) || c == '$').len()..];
            let specifier = css_module_binding(file, name)?;
            let module = self.index.resolve(&document.path, specifier)?;
            let mut names: Vec<_> = self
                .index
                .file(&module)?
                .facts
                .iter()
                .filter(|fact| fact.kind == NameKind::Class && fact.role == Role::Definition)
                .map(|fact| fact.name.clone())
                .collect();
            names.sort_unstable();
            names.dedup();
            let has_optional_dot = before.ends_with("?.");
            let mut items = self.items(document, start, offset);
            let bracket_start = if has_optional_dot { start } else { start - 1 };
            let bracket_range = document.range(Span { start: bracket_start, end: offset });
            for name in names {
                if name.contains('-') {
                    // `styles.a-b` is a subtraction. The edit replaces the dot, so clients filter by the text with it.
                    let filter =
                        if has_optional_dot { name.to_string() } else { format!(".{name}") };
                    let text = format!("[\"{name}\"]");
                    let range = std::mem::replace(&mut items.range, bracket_range);
                    items.push(name, text, CompletionItemKind::CLASS).filter(filter);
                    items.range = range;
                } else {
                    items.add(name, CompletionItemKind::CLASS);
                }
            }
            return Some(items.response());
        }

        let token = tsrs_astnav::get_token_at_position(file, offset.saturating_sub(1));
        let is_string = matches!(
            token.kind(),
            Kind::StringLiteral
                | Kind::NoSubstitutionTemplateLiteral
                | Kind::TemplateHead
                | Kind::TemplateMiddle
                | Kind::TemplateTail
        );
        let is_class = is_string
            && ast::find_ancestor(token, |node| {
                node.kind() == Kind::JsxAttribute || ast::is_function_like(node)
            })
            .is_some_and(|node| {
                node.kind() == Kind::JsxAttribute
                    && matches!(node.as_jsx_attribute().name.text(), "className" | "class")
            });
        is_class.then(|| self.class_names(document, offset).response())
    }
}
