//! Completion in stylesheets.

use tsrs_lsproto::CompletionItemKind;
use web_syntax::css::{self, Dialect, Node, NodeKind};
use web_syntax::{NameKind, Span};

use crate::Workspace;
use crate::color::NAMED;
use crate::completion::{is_word, word_start};
use crate::data::{self, Property};
use crate::document::{Document, Style};
use crate::items::Items;
use crate::paths::{Use, style_path_at};

/// At-rules whose blocks have declarations; those of others have rules.
const WITH_DECLARATIONS: [&str; 14] = [
    "@font-face",
    "@page",
    "@counter-style",
    "@property",
    "@position-try",
    "@view-transition",
    "@mixin",
    "@include",
    "@if",
    "@else",
    "@each",
    "@for",
    "@while",
    "@function",
];

/// Whether declarations can be written in the block: conditions such as `@media` have what is around them.
fn takes_declarations(style: &Style, node: &Node) -> bool {
    let mut node = node;
    loop {
        match node.kind {
            NodeKind::Rule => return true,
            NodeKind::AtRule => {
                let name = node.name.text(style.source);
                if WITH_DECLARATIONS.contains(&name) {
                    return true;
                }
                if name.ends_with("keyframes") {
                    return false;
                }
            }
            NodeKind::Declaration => {}
        }
        match node.parent {
            Some(parent) => node = &style.sheet.nodes[parent as usize],
            None => return false,
        }
    }
}

/// The number before the cursor and where it starts: `10`, `-.5`.
fn number_before(before: &str) -> Option<usize> {
    let start = before.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').len();
    let digits = before[..start].trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').len();
    let is_number = before[digits..start].bytes().any(|b| b.is_ascii_digit())
        && !before[..digits]
            .ends_with(|c: char| is_word(c) && c != '-' || matches!(c, '#' | '$' | '@'));
    let is_negative = before[..digits].ends_with('-') && !before[..digits - 1].ends_with(is_word);
    is_number.then(|| digits - usize::from(is_negative))
}

struct Request<'a> {
    workspace: &'a Workspace,
    document: &'a Document,
    style: &'a Style<'a>,
    /// Offsets in the style's source.
    position: u32,
    start: u32,
    /// What precedes the word in its statement.
    statement: &'a str,
    statement_start: usize,
}

impl Request<'_> {
    fn items_from(&self, start: u32) -> Items {
        let offset = self.style.start;
        self.workspace.items(self.document, offset + start, offset + self.position)
    }

    fn items(&self) -> Items {
        self.items_from(self.start)
    }

    fn word(&self) -> &str {
        &self.style.source[self.start as usize..self.position as usize]
    }

    fn after(&self) -> &str {
        &self.style.source[self.position as usize..]
    }

    fn add_names(&self, items: &mut Items, kind: NameKind, item_kind: CompletionItemKind) {
        for name in self.workspace.index.defined_names(kind, &self.document.path) {
            items.add(name, item_kind).rank(10);
        }
    }

    fn at_rules(&self) -> Items {
        let mut items = self.items_from(self.start - 1);
        for rule in &data::css().at_rules {
            let name = format!("@{}", rule.name);
            items.add(name, CompletionItemKind::KEYWORD).explained(format!("at:{}", rule.name));
        }
        if self.style.dialect == Dialect::Scss {
            for rule in data::SCSS_AT_RULES {
                items.add(format!("@{rule}"), CompletionItemKind::KEYWORD);
            }
        }
        items
    }

    /// `@media screen and (min-width: 1px)`, `@container`, `@supports`
    fn condition(&self, rule: &str) -> Items {
        let mut items = self.items();
        let open = self.statement.rfind('(').filter(|&at| !self.statement[at..].contains(')'));
        let Some(open) = open else {
            if rule == "@media" {
                for kind in data::MEDIA_TYPES {
                    items.add(kind, CompletionItemKind::KEYWORD).rank(0);
                }
                for (feature, _) in data::MEDIA_FEATURES {
                    items
                        .push(
                            format!("({feature})"),
                            format!("({feature})"),
                            CompletionItemKind::PROPERTY,
                        )
                        .snippet(&format!("({feature}: $0)"))
                        .rank(5);
                }
            }
            return items;
        };
        let inside = &self.statement[open + 1..];
        if rule == "@supports" {
            match inside.split_once(':') {
                Some((name, _)) => self.values(&mut items, name.trim()),
                None => self.properties(&mut items),
            }
            return items;
        }
        if let Some((name, _)) = inside.split_once(':') {
            let name = name.trim();
            let values = data::MEDIA_FEATURES.iter().find(|(feature, _)| *feature == name);
            for value in values.map_or("", |(_, values)| *values).split_ascii_whitespace() {
                items.add(value, CompletionItemKind::VALUE);
            }
            return items;
        }
        let has_colon = self.after().trim_start_matches(is_word).trim_start().starts_with(':');
        for (i, (feature, _)) in data::MEDIA_FEATURES.iter().enumerate() {
            let text = if has_colon { (*feature).to_string() } else { format!("{feature}: ") };
            items.push(*feature, text, CompletionItemKind::PROPERTY).rank(i as u32);
        }
        items
    }

    fn colors(items: &mut Items) {
        for name in data::COLOR_KEYWORDS {
            items.add(name, CompletionItemKind::COLOR).rank(30);
        }
        for name in data::COLOR_FUNCTIONS {
            items.add(name, CompletionItemKind::FUNCTION).rank(31);
        }
        let mut names = NAMED.split_ascii_whitespace();
        while let (Some(name), Some(hex)) = (names.next(), names.next()) {
            // Clients show the color for a color's code.
            items.add(name, CompletionItemKind::COLOR).rank(32).markdown(Some(format!("#{hex}")));
        }
    }

    fn values(&self, items: &mut Items, name: &str) {
        let property = data::css().property(name);
        if let Some(property) = property {
            for value in &property.values {
                items
                    .add(value.name, CompletionItemKind::VALUE)
                    .rank(5)
                    .explained(format!("value:{name}:{}", value.name));
            }
            let extra = data::EXTRA_VALUES.iter().find(|(extra, _)| *extra == name);
            let kinds = data::KINDS.iter().filter(|(kind, _)| property.accepts(kind));
            for (_, values) in extra.into_iter().chain(kinds) {
                for value in values.split_ascii_whitespace() {
                    if !property.values.iter().any(|listed| listed.name == value) {
                        items.add(value, CompletionItemKind::VALUE).rank(6);
                    }
                }
            }
            if property.accepts("color") {
                Self::colors(items);
            }
        } else if name.starts_with(['-', '$', '@']) {
            Self::colors(items);
        }
        let is_transition = matches!(name, "transition" | "transition-property" | "will-change");
        if is_transition {
            for property in &data::css().properties {
                if !property.item.name.starts_with('-') {
                    items.add(property.item.name, CompletionItemKind::PROPERTY).rank(20);
                }
            }
        }
        for value in data::GLOBAL_VALUES {
            items.add(*value, CompletionItemKind::KEYWORD).rank(40);
        }
        for name in
            self.workspace.index.defined_names(NameKind::CustomProperty, &self.document.path)
        {
            let text = format!("var({name})");
            items.push(text.clone(), text, CompletionItemKind::VARIABLE).rank(35);
        }
        match self.style.dialect {
            Dialect::Css => {}
            Dialect::Scss => {
                self.add_names(items, NameKind::Variable, CompletionItemKind::VARIABLE);
                self.add_names(items, NameKind::Function, CompletionItemKind::FUNCTION);
            }
            Dialect::Less => {
                self.add_names(items, NameKind::Variable, CompletionItemKind::VARIABLE);
                for function in data::LESS_FUNCTIONS.split_ascii_whitespace() {
                    items.add(function, CompletionItemKind::FUNCTION).rank(36);
                }
            }
        }
    }

    fn properties(&self, items: &mut Items) {
        // The rest of the line may already have the colon and the semicolon.
        let rest = self.after().trim_start_matches(is_word);
        let line = rest.lines().next().unwrap_or_default();
        let has_colon = line.trim_start().starts_with(':');
        let is_last = line.trim().is_empty() || line.trim_start().starts_with('}');
        let is_prefixed = self.word().starts_with('-');
        let add = |items: &mut Items, name: &str, kind: CompletionItemKind, rank: u32| {
            let added =
                items.push(name, format!("{name}{}", if has_colon { "" } else { ": " }), kind);
            let added = if has_colon || !is_last || self.statement.contains('(') {
                added
            } else {
                added.snippet(&format!("{name}: $0;"))
            };
            added.rank(rank).explained(format!("property:{name}"));
        };
        for Property { item, relevance, .. } in &data::css().properties {
            if item.name.starts_with('-') == is_prefixed {
                add(items, item.name, CompletionItemKind::PROPERTY, 100 - u32::from(*relevance));
            }
        }
        for name in
            self.workspace.index.defined_names(NameKind::CustomProperty, &self.document.path)
        {
            add(items, &name, CompletionItemKind::VARIABLE, 200);
        }
    }

    fn elements(items: &mut Items, rank: u32) {
        for tag in &data::html().tags {
            items
                .add(tag.item.name, CompletionItemKind::KEYWORD)
                .rank(rank)
                .explained(format!("tag:{}", tag.item.name));
        }
    }

    /// Classes and ids that markup has are offered before a stylesheet has them.
    fn selectors(&self, kind: NameKind) -> Items {
        let mut items = self.items();
        let mut names = self.workspace.index.defined_names(kind, &self.document.path);
        names.extend(self.workspace.index.used_names(kind));
        names.sort_unstable();
        names.dedup();
        for name in names {
            items.add(name, CompletionItemKind::CLASS);
        }
        items
    }

    fn pseudo(&self) -> Items {
        let before = &self.style.source[..self.start as usize];
        let (list, key) = if before.ends_with("::") {
            (&data::css().pseudo_elements, "element")
        } else {
            (&data::css().pseudo_classes, "class")
        };
        let mut items = self.items();
        for item in list {
            let is_prefixed = item.name.starts_with('-');
            items
                .add(item.name, CompletionItemKind::KEYWORD)
                .rank(u32::from(is_prefixed))
                .explained(format!("{key}:{}", item.name));
        }
        items
    }

    /// `inline`: the source is a `style` attribute, which has declarations only.
    fn complete(&self, inline: bool) -> Items {
        let source = self.style.source;
        let dialect = self.style.dialect;
        let sigil = source[..self.start as usize].chars().next_back();
        let statement = self.statement;

        if let Some(path) = style_path_at(source, self.statement_start, self.position as usize) {
            return self.path(path);
        }
        if let Some(span) =
            css::unfinished_important(source, dialect, &self.style.sheet, self.position)
        {
            let span = span.shifted(self.style.start);
            let mut items = self.workspace.items(self.document, span.start, span.end);
            items.add("!important", CompletionItemKind::KEYWORD);
            return items;
        }
        if sigil == Some('!') {
            return self.items();
        }
        let variable_sigil = match dialect {
            Dialect::Css => None,
            Dialect::Scss => Some('$'),
            Dialect::Less => Some('@'),
        };
        let is_value = statement.contains(':');
        if sigil == variable_sigil && sigil.is_some() && (is_value || sigil == Some('$')) {
            let mut items = self.items_from(self.start - 1);
            self.add_names(&mut items, NameKind::Variable, CompletionItemKind::VARIABLE);
            return items;
        }
        if sigil == Some('@') && !inline {
            return self.at_rules();
        }
        if let Some(rule) = ["@media", "@container", "@supports"]
            .into_iter()
            .find(|rule| statement.starts_with(rule))
        {
            return self.condition(rule);
        }
        if statement.starts_with("@include") {
            let mut items = self.items();
            self.add_names(&mut items, NameKind::Mixin, CompletionItemKind::FUNCTION);
            return items;
        }
        if statement.starts_with("@apply") {
            return self.workspace.class_names(self.document, self.style.start + self.position);
        }
        if statement.starts_with("@extend") && sigil == Some('%') {
            let mut items = self.items();
            self.add_names(&mut items, NameKind::Placeholder, CompletionItemKind::CLASS);
            return items;
        }

        let property = statement.split(':').next().unwrap_or_default().trim_end();
        let block = self.style.sheet.block_at(self.position);
        let in_block = inline || block.is_some_and(|node| takes_declarations(self.style, node));
        // `a:hover` in a block starts a rule, though `a` could be a property.
        let is_nested_selector = !inline
            && data::css().property(property).is_none()
            && (data::html().tag(property).is_some()
                || property.contains(['.', '#', '&', ' ', '>']));
        let is_declaration = is_value
            && !is_nested_selector
            && (!property.is_empty()
                && property.chars().all(is_word)
                && (in_block || property.starts_with("--"))
                || property.starts_with(['$', '@']) && property[1..].chars().all(is_word));
        if is_declaration {
            return self.declaration(property);
        }
        if inline {
            let mut items = self.items();
            if statement.is_empty() {
                self.properties(&mut items);
            }
            return items;
        }
        match sigil {
            Some('.') => return self.selectors(NameKind::Class),
            Some('#') => return self.selectors(NameKind::Id),
            Some(':') => return self.pseudo(),
            _ => {}
        }
        let mut items = self.items();
        if statement.starts_with('@') || statement.ends_with('[') {
            return items;
        }
        let is_keyframe = block.is_some_and(|node| {
            node.kind == NodeKind::AtRule && node.name.text(source).ends_with("keyframes")
        });
        if is_keyframe {
            for name in ["from", "to"] {
                items.add(name, CompletionItemKind::KEYWORD);
            }
            return items;
        }
        if in_block && statement.is_empty() {
            self.properties(&mut items);
            // Rules can be in rules. The names of properties are the likely ones.
            if !self.word().starts_with('-') {
                Self::elements(&mut items, 300);
            }
        } else if !self.word().starts_with('-') {
            Self::elements(&mut items, 0);
        }
        items
    }

    fn declaration(&self, property: &str) -> Items {
        let source = self.style.source;
        let before = &source[..self.position as usize];
        if let Some(start) = number_before(before) {
            let number =
                before[start..].trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
            let mut items = self.items_from(start as u32);
            for (i, unit) in data::units(data::css().property(property)).into_iter().enumerate() {
                items.add(format!("{number}{unit}"), CompletionItemKind::UNIT).rank(i as u32);
            }
            return items;
        }
        // The members of a Sass module: `math.div`
        if self.statement.ends_with('.')
            && self.style.dialect == Dialect::Scss
            && let Some((_, members)) = data::SASS_MODULES
                .iter()
                .find(|(name, _)| self.statement.trim_end_matches('.').ends_with(name))
        {
            let mut items = self.items();
            for member in members.split_ascii_whitespace() {
                items.add(format!("{member}()"), CompletionItemKind::FUNCTION);
            }
            self.add_names(&mut items, NameKind::Function, CompletionItemKind::FUNCTION);
            return items;
        }
        let mut items = self.items();
        if self.statement.ends_with("var(") || self.word().starts_with("--") {
            self.add_names(&mut items, NameKind::CustomProperty, CompletionItemKind::VARIABLE);
            return items;
        }
        if self.style.dialect == Dialect::Scss && self.statement.ends_with('.') {
            self.add_names(&mut items, NameKind::Function, CompletionItemKind::FUNCTION);
            return items;
        }
        if matches!(property, "animation" | "animation-name") {
            self.add_names(&mut items, NameKind::Keyframes, CompletionItemKind::REFERENCE);
        }
        self.values(&mut items, property);
        items
    }

    fn path(&self, path: Span) -> Items {
        let source = self.style.source;
        let written = &source[path.start as usize..self.position as usize];
        let rule = self.statement.split_ascii_whitespace().next().unwrap_or_default();
        let is_module = matches!(rule, "@use" | "@forward")
            || rule == "@import" && self.style.dialect == Dialect::Scss;
        if is_module && !written.contains('/') {
            let mut items = self.workspace.items(
                self.document,
                self.style.start + path.start,
                self.style.start + path.end,
            );
            if rule != "@import" {
                for (name, _) in data::SASS_MODULES {
                    items.add(format!("sass:{name}"), CompletionItemKind::MODULE).rank(2);
                }
            }
            self.workspace.add_paths(&mut items, self.document, written, Use::SassModule);
            return items;
        }
        let start = path.start as usize + written.rfind('/').map_or(0, |slash| slash + 1);
        let mut items = self.workspace.items(
            self.document,
            self.style.start + start as u32,
            self.style.start + path.end,
        );
        let kind = if is_module {
            Use::SassModule
        } else if rule == "@import" {
            Use::Stylesheet
        } else if self.statement.contains("@font-face") || self.statement.starts_with("src") {
            Use::Any
        } else {
            Use::Image
        };
        self.workspace.add_paths(&mut items, self.document, written, kind);
        items
    }
}

impl Workspace {
    pub(crate) fn style_completion(
        &self,
        document: &Document,
        style: &Style,
        offset: u32,
        inline: bool,
    ) -> Items {
        let source = style.source;
        let position = offset - style.start;
        let start = word_start(source, position);
        let statement_start = source[..start as usize].rfind(['{', '}', ';']).map_or(0, |i| i + 1);
        // An interpolation is a part of its statement: `#{$a} `.
        let statement_start = match style.sheet.declaration_at(position) {
            Some(node)
                if (node.range.start as usize) < statement_start && node.name.end < start =>
            {
                node.range.start as usize
            }
            _ => statement_start,
        };
        let statement = without_comments(&source[statement_start..start as usize]);
        let request = Request {
            workspace: self,
            document,
            style,
            position,
            start,
            statement: statement.trim_start(),
            statement_start,
        };
        if css::is_comment(source, style.dialect, position) {
            return request.items();
        }
        request.complete(inline)
    }
}

/// The statement after the comments before it.
fn without_comments(statement: &str) -> &str {
    let after_block = statement.rfind("*/").map_or(statement, |end| &statement[end + 2..]);
    let trimmed = after_block.trim_start();
    if trimmed.starts_with("//") {
        return trimmed.rfind('\n').map_or("", |end| &trimmed[end + 1..]);
    }
    after_block
}
