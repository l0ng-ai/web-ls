use tsrs_ast::{self as ast, Kind, SourceFile};
use tsrs_core::P;
use tsrs_lsproto::{self as lsproto, CompletionItemKind};
use web_index::{FileKind, css_module_binding};
use web_syntax::css::{self, Dialect, NodeKind};
use web_syntax::{NameKind, Role, Span, html};

use crate::Workspace;
use crate::data::{AT_RULES, COLORS, GLOBAL_VALUES, PROPERTIES, PSEUDO_CLASSES, PSEUDO_ELEMENTS};
use crate::document::{Document, Style};
use crate::{markup, tailwind};

/// Items that replace the word before the cursor.
struct Items {
    range: lsproto::Range,
    /// Whether typing on gives other items.
    is_incomplete: bool,
    list: Vec<lsproto::CompletionItem>,
}

impl Items {
    fn add(&mut self, label: impl Into<String>, kind: CompletionItemKind) {
        let label = label.into();
        let text = label.clone();
        self.add_text(label, text, kind);
    }

    fn add_text(&mut self, label: String, text: String, kind: CompletionItemKind) {
        self.list.push(lsproto::CompletionItem {
            label,
            kind: Some(kind),
            text_edit: Some(lsproto::TextEditOrInsertReplaceEdit {
                text_edit: Some(lsproto::TextEdit { range: self.range, new_text: text }),
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    fn response(self) -> lsproto::CompletionResponse {
        lsproto::CompletionResponse {
            list: Some(lsproto::CompletionList {
                items: self.list,
                is_incomplete: self.is_incomplete,
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

/// Where the word that ends at `offset` starts.
fn word_start(text: &str, offset: u32) -> u32 {
    let before = &text[..offset as usize];
    before.trim_end_matches(is_word).len() as u32
}

impl Workspace {
    fn items(document: &Document, start: u32, end: u32) -> Items {
        Items { range: document.range(Span { start, end }), is_incomplete: false, list: Vec::new() }
    }

    pub(crate) fn completion(
        &self,
        document: &Document,
        position: lsproto::Position,
    ) -> lsproto::CompletionResponse {
        let offset = document.offset(position);
        if let Some(style) = document.style_at(offset) {
            return self.style_completion(document, &style, offset);
        }
        if document.kind == FileKind::Markup {
            let in_class =
                html::parse(&document.text).class_values.iter().any(|value| value.touches(offset));
            if in_class {
                return self.class_names(document, offset).response();
            }
            if document.path.ends_with(".html") || document.path.ends_with(".htm") {
                return Self::markup_completion(document, offset);
            }
        }
        Items { range: lsproto::Range::default(), is_incomplete: false, list: Vec::new() }
            .response()
    }

    fn markup_completion(document: &Document, offset: u32) -> lsproto::CompletionResponse {
        let mut items = Self::items(document, word_start(&document.text, offset), offset);
        match markup::context(&document.text, offset as usize) {
            Some(markup::Context::Tag) => {
                for tag in markup::tags() {
                    items.add(tag, CompletionItemKind::PROPERTY);
                }
            }
            Some(markup::Context::Attribute { tag }) => {
                for attribute in markup::attributes(tag) {
                    items.add(attribute, CompletionItemKind::FIELD);
                }
            }
            Some(markup::Context::Value { tag, attribute }) => {
                for value in markup::values(tag, attribute) {
                    items.add(value, CompletionItemKind::VALUE);
                }
            }
            None => {}
        }
        items.response()
    }

    fn class_names(&self, document: &Document, offset: u32) -> Items {
        // Utility names such as `md:hover:flex` and `w-1/2` are one word.
        let before = &document.text[..offset as usize];
        let start = before
            .rfind(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`'))
            .map_or(0, |i| i as u32 + 1);
        let mut items = Self::items(document, start, offset);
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
                items.add(utility.name, kind);
                if let Some(item) = items.list.last_mut() {
                    item.detail = (!utility.css.is_empty()).then_some(utility.css);
                }
            }
        }
        items
    }

    fn style_completion(
        &self,
        document: &Document,
        style: &Style,
        offset: u32,
    ) -> lsproto::CompletionResponse {
        let source = style.source;
        let position = offset - style.start;
        let start = word_start(source, position);
        let word = &source[start as usize..position as usize];
        let sigil = source[..start as usize].chars().next_back();
        // What precedes the word in its statement.
        let statement_start = source[..start as usize].rfind(['{', '}', ';']).map_or(0, |i| i + 1);
        let statement = source[statement_start..start as usize].trim_start();
        let from = |start: u32| Self::items(document, style.start + start, offset);
        let add_names = |items: &mut Items, kind: NameKind, item_kind: CompletionItemKind| {
            for name in self.index.defined_names(kind, &document.path) {
                items.add(name, item_kind);
            }
        };

        if let Some(span) = css::unfinished_important(source, style.dialect, &style.sheet, position)
        {
            let span = span.shifted(style.start);
            let mut items = Self::items(document, span.start, span.end);
            items.add("!important", CompletionItemKind::KEYWORD);
            return items.response();
        }
        if sigil == Some('!') {
            return from(start).response();
        }
        let variable_sigil = match style.dialect {
            Dialect::Css => None,
            Dialect::Scss => Some('$'),
            Dialect::Less => Some('@'),
        };
        let is_value = statement.contains(':');
        if sigil == variable_sigil && sigil.is_some() && (is_value || sigil == Some('$')) {
            let mut items = from(start - 1);
            add_names(&mut items, NameKind::Variable, CompletionItemKind::VARIABLE);
            return items.response();
        }
        if sigil == Some('@') {
            let mut items = from(start - 1);
            for rule in AT_RULES {
                items.add(*rule, CompletionItemKind::KEYWORD);
            }
            if style.dialect == Dialect::Scss {
                for rule in [
                    "@use",
                    "@forward",
                    "@mixin",
                    "@include",
                    "@function",
                    "@return",
                    "@extend",
                    "@if",
                    "@else",
                    "@each",
                    "@for",
                    "@while",
                ] {
                    items.add(rule, CompletionItemKind::KEYWORD);
                }
            }
            return items.response();
        }
        if statement.starts_with("@include") {
            let mut items = from(start);
            add_names(&mut items, NameKind::Mixin, CompletionItemKind::FUNCTION);
            return items.response();
        }
        if statement.starts_with("@apply") {
            return self.class_names(document, offset).response();
        }
        if statement.starts_with("@extend") && sigil == Some('%') {
            let mut items = from(start);
            add_names(&mut items, NameKind::Placeholder, CompletionItemKind::CLASS);
            return items.response();
        }
        if sigil == Some('.') {
            let mut items = from(start);
            add_names(&mut items, NameKind::Class, CompletionItemKind::CLASS);
            return items.response();
        }

        let property = statement.split(':').next().unwrap_or_default().trim_end();
        let in_block =
            style.sheet.block_at(position).is_some_and(|node| node.kind != NodeKind::Declaration);
        let is_declaration = is_value
            && !property.is_empty()
            && property.chars().all(is_word)
            && (in_block || property.starts_with("--"))
            || is_value && property.starts_with(['$', '@']) && property[1..].chars().all(is_word);
        if is_declaration {
            let mut items = from(start);
            let in_var = statement.ends_with("var(");
            if in_var || word.starts_with("--") {
                add_names(&mut items, NameKind::CustomProperty, CompletionItemKind::VARIABLE);
                return items.response();
            }
            if matches!(property, "animation" | "animation-name") {
                add_names(&mut items, NameKind::Keyframes, CompletionItemKind::REFERENCE);
            }
            if let Some((_, values)) = PROPERTIES.iter().find(|(name, _)| *name == property) {
                for value in values.split_ascii_whitespace() {
                    if value == "<color>" {
                        for color in COLORS {
                            items.add(*color, CompletionItemKind::COLOR);
                        }
                    } else {
                        items.add(value, CompletionItemKind::VALUE);
                    }
                }
            }
            for value in GLOBAL_VALUES {
                items.add(*value, CompletionItemKind::KEYWORD);
            }
            for name in self.index.defined_names(NameKind::CustomProperty, &document.path) {
                let text = format!("var({name})");
                items.add_text(text.clone(), text, CompletionItemKind::VARIABLE);
            }
            if style.dialect == Dialect::Scss {
                add_names(&mut items, NameKind::Variable, CompletionItemKind::VARIABLE);
                add_names(&mut items, NameKind::Function, CompletionItemKind::FUNCTION);
            }
            return items.response();
        }
        if sigil == Some(':') {
            let double = source[..start as usize].ends_with("::");
            let mut items = from(start);
            for name in if double { PSEUDO_ELEMENTS } else { PSEUDO_CLASSES } {
                items.add(*name, CompletionItemKind::KEYWORD);
            }
            return items.response();
        }
        let mut items = from(start);
        if in_block && statement.is_empty() {
            // The rest of the line may already have the colon.
            let has_colon = source[position as usize..]
                .trim_start_matches(is_word)
                .trim_start_matches(' ')
                .starts_with(':');
            let suffix = if has_colon { "" } else { ": " };
            for (name, _) in PROPERTIES {
                items.add_text(
                    (*name).to_string(),
                    format!("{name}{suffix}"),
                    CompletionItemKind::PROPERTY,
                );
            }
            for name in self.index.defined_names(NameKind::CustomProperty, &document.path) {
                let text = format!("{name}{suffix}");
                items.add_text(name.into(), text, CompletionItemKind::VARIABLE);
            }
        }
        items.response()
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
            let mut items = Self::items(document, start, offset);
            let bracket_start = if has_optional_dot { start } else { start - 1 };
            let bracket_range = document.range(Span { start: bracket_start, end: offset });
            for name in names {
                if name.contains('-') {
                    // `styles.a-b` is a subtraction. The edit replaces the dot, so clients filter by the text with it.
                    let filter =
                        if has_optional_dot { name.to_string() } else { format!(".{name}") };
                    let text = format!("[\"{name}\"]");
                    let range = std::mem::replace(&mut items.range, bracket_range);
                    items.add_text(name.into(), text, CompletionItemKind::CLASS);
                    items.range = range;
                    if let Some(item) = items.list.last_mut() {
                        item.filter_text = Some(filter);
                    }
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
