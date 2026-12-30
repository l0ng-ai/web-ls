//! Completion in HTML and in the templates of components.

use rustc_hash::{FxHashMap, FxHashSet};
use tsrs_lsproto::{self as lsproto, CompletionItemKind};
use web_syntax::Span;
use web_syntax::css::{self, Dialect};
use web_syntax::markup::{self, Language, Place, Tree};
use web_syntax::{NameKind, html};

use crate::angular::Declaration;
use crate::component::{self, Import, Interface};
use crate::data;
use crate::document::{Document, Style};
use crate::items::{Added, Items};
use crate::paths::use_of_attribute;
use crate::project::Project;
use crate::vocabulary::{self, Word};
use crate::{Workspace, is_angular_template};

/// How many declarations that are not imported yet one answer has.
const MAX_IMPORTABLE: usize = 200;

struct Request<'a> {
    workspace: &'a Workspace,
    document: &'a Document,
    text: &'a str,
    language: Language,
    is_angular: bool,
    tree: Tree,
    offset: u32,
    project: Option<&'a Project<'a>>,
}

/// Whether an expression in braces, `{name}` or `{{ name }}`, is open at the end of a part of an attribute's value.
fn is_in_expression(before: &str) -> bool {
    before.rfind('{') > before.rfind('}')
}

/// `onUpdateValue` -> `update-value`
fn kebab(name: &str) -> String {
    let mut result = String::with_capacity(name.len() + 4);
    for (i, c) in name.char_indices() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                result.push('-');
            }
            result.push(c.to_ascii_lowercase());
        } else {
            result.push(c);
        }
    }
    result
}

fn is_component_name(tag: &str) -> bool {
    tag.starts_with(|c: char| c.is_ascii_uppercase()) || tag.contains('.')
}

/// The name of an event from its property: `onClick`, `onclick`.
fn event_of(property: &str) -> Option<&str> {
    property.strip_prefix("on").filter(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
}

fn lower_first(name: &str) -> String {
    let mut characters = name.chars();
    let first = characters.next().map(|c| c.to_ascii_lowercase());
    first.into_iter().chain(characters).collect()
}

/// Whether the name has the letters in their order, like the client's filter.
fn has_letters(name: &str, letters: &str) -> bool {
    let mut characters = name.chars().map(|c| c.to_ascii_lowercase());
    letters.chars().all(|letter| characters.any(|c| c == letter.to_ascii_lowercase()))
}

/// `*ngIf`, `[ngIf]` and `(ngIf)` without what is around the name.
fn bare(attribute: &str) -> &str {
    attribute.trim_matches(['*', '[', ']', '(', ')'])
}

/// Declarations with the name that the user can write for each.
type Offers<'a> = Vec<(&'a str, &'a Declaration)>;

/// The first ones by how well they fit what was typed, and whether that leaves some out.
fn closest<'a>(mut offers: Offers<'a>, typed: &str) -> (Offers<'a>, bool) {
    offers
        .sort_by_key(|(name, declaration)| (!name.starts_with(typed), *name, declaration.class()));
    offers.dedup_by_key(|(name, declaration)| (*name, declaration.class()));
    let is_cut = offers.len() > MAX_IMPORTABLE;
    offers.truncate(MAX_IMPORTABLE);
    (offers, is_cut)
}

impl Request<'_> {
    fn items(&self, start: u32) -> Items {
        self.workspace.items(self.document, start, self.offset)
    }

    fn after(&self) -> &str {
        &self.text[self.offset as usize..]
    }

    fn is_root(&self) -> bool {
        self.tree.ancestors(self.offset).next().is_none()
    }

    fn add_word<'i>(items: &'i mut Items, word: &Word, kind: CompletionItemKind) -> Added<'i> {
        items
            .push(word.name, word.name, kind)
            .snippet(word.snippet)
            .markdown(Some(word.documentation()))
    }

    fn tags(&self, name: Span) -> Result<Items, lsproto::Error> {
        let mut items = self.items(name.start);
        let typed = &self.text[name.start as usize..self.offset as usize];
        let is_root = self.is_root();
        // `<Table.Cell`: the members of a component are TypeScript's.
        if typed.contains('.') {
            return Ok(items);
        }
        // Something after the name is a part of an existing tag.
        let is_new = !self.after().starts_with(|c: char| c.is_alphanumeric() || c == '-');
        if is_root && is_new {
            for block in vocabulary::blocks(self.language) {
                let start = name.start - 1;
                let range = self.document.range(Span { start, end: self.offset });
                let outer = std::mem::replace(&mut items.range, range);
                Self::add_word(&mut items, block, CompletionItemKind::SNIPPET)
                    .filter(format!("<{}", block.name))
                    .rank(0);
                items.range = outer;
            }
        }
        // The blocks of a Vue component are all there is outside of one.
        if is_root && self.language == Language::Vue {
            return Ok(items);
        }
        let importer = component::Importer::new(self.document, self.language);
        let (components, is_incomplete) =
            self.workspace.components(self.document, self.language, self.project, typed)?;
        items.is_incomplete = is_incomplete && self.language != Language::Html;
        for component in components {
            let label =
                if typed.contains('-') { kebab(&component.name) } else { component.name.clone() };
            let edits = importer.edits(&component);
            let is_imported = component.import == Import::Present;
            items
                .add(label, CompletionItemKind::CLASS)
                .rank(if is_imported { 1 } else { 2 })
                .detail(component.detail)
                .edits(edits);
        }
        if self.is_angular {
            self.angular_tags(&mut items, typed)?;
        }
        for word in vocabulary::elements(self.language, self.is_angular) {
            if items.list.iter().any(|item| item.label == word.name) {
                continue;
            }
            Self::add_word(&mut items, word, CompletionItemKind::KEYWORD).rank(3);
        }
        for tag in &data::html().tags {
            let name = tag.item.name;
            let is_page = matches!(name, "html" | "head" | "body" | "base" | "meta" | "title");
            if is_page && matches!(self.language, Language::Vue) {
                continue;
            }
            items
                .add(name, CompletionItemKind::PROPERTY)
                .rank(if is_page { 6 } else { 5 })
                .explained(format!("tag:{name}"));
        }
        Ok(items)
    }

    fn angular_tags(&self, items: &mut Items, typed: &str) -> Result<(), lsproto::Error> {
        let scope = self.workspace.angular_scope(&self.document.path);
        let named = |list: &'_ [std::sync::Arc<Declaration>]| -> Vec<(String, usize)> {
            let tags = list.iter().enumerate().flat_map(|(i, declaration)| {
                let own = declaration.selectors.iter().filter(|own| own.attributes.is_empty());
                own.filter_map(move |own| Some((own.tag.clone()?, i)))
            });
            tags.collect()
        };
        for (tag, i) in named(&scope.available) {
            items.add(tag, CompletionItemKind::CLASS).rank(1).detail(scope.available[i].origin());
        }
        let Some(project) = self.project else {
            return Ok(());
        };
        if typed.is_empty() {
            items.is_incomplete = true;
            return Ok(());
        }
        let found = named(&scope.importable);
        let offers = found
            .iter()
            .filter(|(tag, _)| has_letters(tag, typed))
            .map(|(tag, i)| (tag.as_str(), &*scope.importable[*i]))
            .collect();
        let (offers, is_cut) = closest(offers, typed);
        items.is_incomplete |= is_cut;
        let wanted: Vec<&Declaration> = offers.iter().map(|offer| offer.1).collect();
        let commands = self.workspace.angular_imports(project, &scope, &wanted)?;
        for (tag, declaration) in offers {
            if let Some(command) = commands.get(declaration.class()) {
                items
                    .add(tag, CompletionItemKind::CLASS)
                    .rank(2)
                    .detail(format!("{} ({})", declaration.class(), declaration.origin()))
                    .command(Some(command.clone()));
            }
        }
        Ok(())
    }

    fn closing_tag(&self, name: Span) -> Items {
        let mut items = self.items(name.start);
        if let Some(tag) = self.tree.open_tag_at(self.text, self.offset) {
            let rest = self.after().trim_start_matches(|c: char| c.is_alphanumeric() || c == '-');
            let end = if rest.starts_with('>') { "" } else { ">" };
            items.push(tag, format!("{tag}{end}"), CompletionItemKind::PROPERTY);
        } else {
            for tag in &data::html().tags {
                items.add(tag.item.name, CompletionItemKind::PROPERTY);
            }
        }
        items
    }

    /// What to insert for an attribute with a value.
    fn attribute_snippet(name: &str, is_flag: bool, has_value: bool) -> String {
        if is_flag || has_value { name.to_string() } else { format!("{name}=\"$0\"") }
    }

    fn attributes(
        &self,
        element: u32,
        name: Span,
        has_value: bool,
    ) -> Result<Items, lsproto::Error> {
        let element = &self.tree.elements[element as usize];
        let tag = element.tag.text(self.text);
        let typed = &self.text[name.start as usize..self.offset as usize];
        let is_vue = self.language == Language::Vue;

        if is_vue && typed.contains('.') && typed.starts_with(['@', ':', 'v']) {
            let dot = typed.rfind('.').map_or(0, |dot| dot as u32 + 1);
            let mut items = self.items(name.start + dot);
            for modifier in vocabulary::modifiers(typed).split(' ') {
                if !typed.contains(&format!(".{modifier}.")) {
                    items.add(modifier, CompletionItemKind::KEYWORD);
                }
            }
            return Ok(items);
        }

        // What the element has already.
        let written: FxHashSet<&str> = element
            .attributes
            .iter()
            .filter(|attribute| attribute.name != name)
            .map(|attribute| attribute.name.text(self.text))
            .collect();
        let mut taken: FxHashSet<String> = written.into_iter().map(str::to_string).collect();
        let mut items = self.items(name.start);
        let blocks = vocabulary::block_attributes(self.language, tag);
        if element.parent.is_none() && !blocks.is_empty() {
            for word in blocks.iter().filter(|word| !taken.contains(word.name)) {
                let added = Self::add_word(&mut items, word, CompletionItemKind::FIELD).rank(0);
                if has_value {
                    added.snippet(word.name);
                }
            }
            return Ok(items);
        }

        // `#name` belongs to the component, which can be the one around a `<template>`.
        if is_vue && (typed.starts_with('#') || typed.starts_with("v-slot:")) {
            self.slots(&mut items, element, typed);
            return Ok(items);
        }

        let is_component = is_component_name(tag)
            || is_vue && tag.contains('-') && data::html().tag(tag).is_none();
        if is_component {
            let start = self.document.range(element.tag).start;
            if let Some(interface) = self.project.and_then(|project| project.interface(start)) {
                self.properties(&mut items, &interface, typed, has_value, &taken);
                taken.extend(interface.properties.into_iter().map(|property| property.name));
            } else if self.language != Language::Astro {
                for word in vocabulary::component_attributes(self.language, tag) {
                    Self::add_word(&mut items, word, CompletionItemKind::PROPERTY).rank(1);
                }
            } else {
                // TypeScript answers for the properties; its answer replaces this one.
                return Ok(self.items(name.start));
            }
        }
        let mut imports = FxHashMap::default();
        if self.is_angular {
            imports = self.angular_bindings(&mut items, element, name, has_value, &mut taken)?;
        }

        if self.language == Language::Astro && is_component {
            for word in vocabulary::hydration() {
                Self::add_word(&mut items, word, CompletionItemKind::KEYWORD).rank(6);
            }
        }
        for word in vocabulary::directives(self.language, self.is_angular) {
            let is_bound = word.snippet.starts_with(':');
            let is_other =
                is_vue && (typed.starts_with('@') || typed.starts_with(':') && !is_bound);
            if is_other
                || [word.name, word.snippet.split('=').next().unwrap_or_default()]
                    .iter()
                    .any(|name| taken.contains(*name))
            {
                continue;
            }
            let command = imports.get(bare(word.name)).cloned();
            let mut added = Self::add_word(&mut items, word, CompletionItemKind::KEYWORD).rank(6);
            if let Some(command) = command {
                added = added.detail(command.title.clone()).command(Some(command));
            }
            if has_value {
                added.snippet(word.name.trim_end_matches(':'));
            }
        }
        let html = data::html();
        let own = html.tag(tag).map_or(0, |tag| tag.attributes.len());
        for (i, attribute) in html.attributes(tag).enumerate() {
            let name = attribute.item.name;
            // The table has some for one element and for all.
            if taken.contains(name) || is_component && i < own {
                continue;
            }
            taken.insert(name.to_string());
            let rank = match name {
                _ if i < own && !name.starts_with("aria-") => 3,
                "class" | "id" | "style" => 4,
                _ if name.starts_with("aria-") => 7,
                _ => 5,
            };
            let key = format!("attribute:{tag}:{name}");
            if let Some(event) = name.strip_prefix("on") {
                self.event(&mut items, event, typed, has_value, rank + 4, key);
                continue;
            }
            if typed.starts_with('@') {
                continue;
            }
            if self.is_angular && typed.starts_with('[') {
                let label = format!("[{name}]");
                let text = Self::attribute_snippet(&label, false, has_value);
                items
                    .push(label, text.clone(), CompletionItemKind::FIELD)
                    .snippet(&text)
                    .rank(rank)
                    .explained(key);
                continue;
            }
            if is_vue && typed.starts_with(':') {
                let label = format!(":{name}");
                let text = Self::attribute_snippet(&label, false, has_value);
                items
                    .push(label, text.clone(), CompletionItemKind::FIELD)
                    .snippet(&text)
                    .rank(rank)
                    .explained(key);
                continue;
            }
            let text = Self::attribute_snippet(name, attribute.is_flag, has_value);
            items
                .push(name, text.clone(), CompletionItemKind::FIELD)
                .snippet(&text)
                .rank(rank)
                .explained(key);
        }
        Ok(items)
    }

    /// An event of HTML, in the form that the language listens to it.
    fn event(
        &self,
        items: &mut Items,
        event: &str,
        typed: &str,
        has_value: bool,
        rank: u32,
        key: String,
    ) {
        let (label, value) = match self.language {
            Language::Vue => (format!("@{event}"), "=\"$0\""),
            Language::Html if self.is_angular => (format!("({event})"), "=\"$0\""),
            Language::Html | Language::Astro => (format!("on{event}"), "=\"$0\""),
            Language::Svelte => (format!("on{event}"), "={$0}"),
        };
        if typed.starts_with(':') {
            return;
        }
        let text = if has_value { label.clone() } else { format!("{label}{value}") };
        items
            .push(label, text.clone(), CompletionItemKind::EVENT)
            .snippet(&text)
            .rank(rank)
            .explained(key);
    }

    fn properties(
        &self,
        items: &mut Items,
        interface: &Interface,
        typed: &str,
        has_value: bool,
        taken: &FxHashSet<String>,
    ) {
        let is_vue = self.language == Language::Vue;
        let is_bound = typed.starts_with(':');
        for property in &interface.properties {
            let documentation =
                (!property.documentation.is_empty()).then(|| property.documentation.clone());
            let rank = if property.is_optional { 2 } else { 1 };
            if is_vue && let Some(event) = event_of(&property.name) {
                if is_bound {
                    continue;
                }
                let event = match event.split_once(':') {
                    Some((name, model)) => {
                        format!("{}:{}", kebab(&lower_first(name)), kebab(model))
                    }
                    None => kebab(&lower_first(event)),
                };
                let label = format!("@{event}");
                if taken.contains(&*label) {
                    continue;
                }
                let text = Self::attribute_snippet(&label, false, has_value);
                items
                    .push(label, text.clone(), CompletionItemKind::EVENT)
                    .snippet(&text)
                    .rank(rank)
                    .detail(property.type_text.clone())
                    .markdown(documentation);
                continue;
            }
            if typed.starts_with('@') {
                continue;
            }
            let name = if is_vue { kebab(&property.name) } else { property.name.clone() };
            let bound = format!(":{name}");
            if [&*name, &*bound, &*property.name].iter().any(|name| taken.contains(*name)) {
                continue;
            }
            let type_text = &*property.type_text;
            let is_text = type_text == "string" || type_text.starts_with('"');
            let is_flag = type_text == "boolean";
            let (label, text) = if !is_vue {
                let value = if is_text { "=\"$0\"" } else { "={$0}" };
                let value = if has_value || is_flag { "" } else { value };
                (name.clone(), format!("{name}{value}"))
            } else if is_bound || !is_text && !is_flag {
                (bound.clone(), Self::attribute_snippet(&bound, false, has_value))
            } else {
                (name.clone(), Self::attribute_snippet(&name, is_flag, has_value))
            };
            let filter = if is_bound || label == name { label.clone() } else { name };
            items
                .push(label, text.clone(), CompletionItemKind::PROPERTY)
                .snippet(&text)
                .filter(filter)
                .rank(rank)
                .detail(property.type_text.clone())
                .markdown(documentation);
        }
    }

    fn slots(&self, items: &mut Items, element: &markup::Element, typed: &str) {
        let is_component = |element: &markup::Element| {
            let tag = element.tag.text(self.text);
            tag != "template" && data::html().tag(tag).is_none()
        };
        let mut current = Some(element);
        while let Some(element) = current.filter(|element| !is_component(element)) {
            current = element.parent.map(|i| &self.tree.elements[i as usize]);
        }
        let prefix = if typed.starts_with('#') { "#" } else { "v-slot:" };
        let interface = current.and_then(|component| {
            self.project?.interface(self.document.range(component.tag).start)
        });
        let mut names = interface.map_or_else(Vec::new, |interface| interface.slots);
        if !names.iter().any(|name| name == "default") {
            names.push("default".to_string());
        }
        for name in names {
            items.add(format!("{prefix}{name}"), CompletionItemKind::FUNCTION);
        }
    }

    /// The inputs, outputs and directives of an element. Returns the commands that import the directives which
    /// `vocabulary` has, by name.
    fn angular_bindings(
        &self,
        items: &mut Items,
        element: &markup::Element,
        name: Span,
        has_value: bool,
        taken: &mut FxHashSet<String>,
    ) -> Result<FxHashMap<String, lsproto::Command>, lsproto::Error> {
        let tag = element.tag.text(self.text);
        let typed = &self.text[name.start as usize..self.offset as usize];
        let scope = self.workspace.angular_scope(&self.document.path);
        let attributes = element.attributes.iter().filter(|attribute| attribute.name != name);
        let written: FxHashSet<&str> =
            attributes.map(|attribute| bare(attribute.name.text(self.text))).collect();
        let known: FxHashSet<&str> =
            vocabulary::directives(self.language, true).map(|word| bare(word.name)).collect();
        // The attributes that put a directive on this element.
        let attributes = |declaration: &'_ Declaration| -> Vec<String> {
            let own = declaration.selectors.iter().filter(|own| own.can_be_on(tag));
            own.filter_map(|own| own.missing_attribute(&written)).map(str::to_string).collect()
        };
        let mut add = |name: &str, declaration: &Declaration, command: Option<lsproto::Command>| {
            let is_input = declaration.inputs.iter().any(|input| input == name);
            let is_structural = declaration.is_structural && tag != "ng-template";
            let label = if is_structural {
                format!("*{name}")
            } else if is_input && typed.starts_with('[') {
                format!("[{name}]")
            } else {
                name.to_string()
            };
            let is_flag = !is_structural && !is_input;
            let text = Self::attribute_snippet(&label, is_flag, has_value);
            items
                .push(label, text.clone(), CompletionItemKind::CLASS)
                .snippet(&text)
                .rank(if command.is_some() { 6 } else { 3 })
                .detail(format!("{} ({})", declaration.class(), declaration.origin()))
                .command(command);
        };
        for declaration in &scope.available {
            for name in attributes(declaration) {
                if !known.contains(&*name) {
                    add(&name, declaration, None);
                }
            }
        }
        let mut commands = FxHashMap::default();
        let mut is_cut = false;
        if let Some(project) = self.project {
            let letters = bare(typed);
            let found: Vec<(String, &Declaration)> = scope
                .importable
                .iter()
                .flat_map(|own| attributes(own).into_iter().map(move |name| (name, &**own)))
                .collect();
            let (own, others): (Offers, Offers) = found
                .iter()
                .map(|(name, declaration)| (name.as_str(), *declaration))
                .partition(|(name, _)| known.contains(name));
            let others = others
                .into_iter()
                .filter(|(name, _)| !letters.is_empty() && has_letters(name, letters))
                .collect();
            let (others, is_more) = closest(others, letters);
            is_cut = is_more || letters.is_empty();
            let wanted: Vec<&Declaration> =
                own.iter().chain(&others).map(|(_, declaration)| *declaration).collect();
            let imports = self.workspace.angular_imports(project, &scope, &wanted)?;
            for (name, declaration) in others {
                if let Some(command) = imports.get(declaration.class()) {
                    add(name, declaration, Some(command.clone()));
                }
            }
            for (name, declaration) in own {
                if let Some(command) = imports.get(declaration.class()) {
                    commands.entry(name.to_string()).or_insert_with(|| command.clone());
                }
            }
        }
        items.is_incomplete |= is_cut;
        // What the components and directives on the element accept.
        for declaration in &scope.available {
            let is_on_element = declaration
                .selectors
                .iter()
                .any(|own| own.can_be_on(tag) && own.missing_attribute(&written).is_none());
            if !is_on_element {
                continue;
            }
            let inputs = declaration.inputs.iter().map(|name| (format!("[{name}]"), name));
            let outputs = declaration.outputs.iter().map(|name| (format!("({name})"), name));
            for (label, name) in inputs.chain(outputs) {
                if written.contains(&**name) || !taken.insert(label.clone()) {
                    continue;
                }
                let is_input = label.starts_with('[');
                if is_input && typed.starts_with('[') {
                    taken.insert(name.clone());
                }
                let kind =
                    if is_input { CompletionItemKind::PROPERTY } else { CompletionItemKind::EVENT };
                let text = Self::attribute_snippet(&label, false, has_value);
                items
                    .push(label, text.clone(), kind)
                    .snippet(&text)
                    .rank(1)
                    .detail(declaration.class());
            }
        }
        Ok(commands)
    }

    fn value(&self, element: u32, attribute: u32, value: Span) -> Items {
        let element = &self.tree.elements[element as usize];
        let tag = element.tag.text(self.text);
        let name = element.attributes[attribute as usize].name.text(self.text);
        let written = &self.text[value.start as usize..self.offset as usize];
        // A list of values, such as `rel="noopener noreferrer"`.
        let word = written.rfind(char::is_whitespace).map_or(0, |i| i as u32 + 1);
        let mut items = self.items(value.start + word);
        if is_component_name(tag)
            || name.starts_with([':', '@', '#', '[', '(', '*'])
            || name.starts_with("v-")
        {
            return items;
        }
        if name == "lang" && element.parent.is_none() && self.language != Language::Html {
            for language in vocabulary::languages(tag) {
                items.add(*language, CompletionItemKind::VALUE);
            }
            return items;
        }
        let refers = matches!(
            name,
            "for"
                | "form"
                | "list"
                | "aria-labelledby"
                | "aria-describedby"
                | "aria-controls"
                | "popovertarget"
        );
        if refers || name == "href" && written.starts_with('#') {
            let prefix = if refers { "" } else { "#" };
            let file = self.workspace.index.file(&self.document.path);
            for fact in file.iter().flat_map(|file| &file.facts) {
                if fact.kind == NameKind::Id && fact.exact {
                    items.add(format!("{prefix}{}", fact.name), CompletionItemKind::REFERENCE);
                }
            }
            return items;
        }
        if let Some(kind) = use_of_attribute(tag, name) {
            let start = value.start + written.rfind('/').map_or(0, |slash| slash as u32 + 1);
            let mut items = self.items(start);
            self.workspace.add_paths(&mut items, self.document, written, kind);
            return items;
        }
        for value in data::html().values(tag, name) {
            items.add(value, CompletionItemKind::VALUE);
        }
        items
    }

    fn text(&self, word: Span) -> Items {
        let typed = word.text(self.text);
        let mut items = self.items(word.start);
        if let Some(at) = typed.rfind('&') {
            let mut items = self.items(word.start + at as u32);
            let end = if self.after().starts_with(';') { "" } else { ";" };
            for (name, character) in data::ENTITIES {
                items
                    .push(
                        format!("&{name};"),
                        format!("&{name}{end}"),
                        CompletionItemKind::CONSTANT,
                    )
                    .detail(*character);
            }
            return items;
        }
        let before = &self.text[..word.start as usize];
        match self.language {
            Language::Html if typed == "!" && self.is_root() && !self.is_angular => {
                items
                    .push("!", "!", CompletionItemKind::SNIPPET)
                    .snippet(vocabulary::HTML_DOCUMENT)
                    .detail("HTML document");
            }
            Language::Html if self.is_angular && typed.starts_with('@') => {
                for word in vocabulary::ANGULAR_BLOCKS {
                    Self::add_word(&mut items, word, CompletionItemKind::KEYWORD);
                }
            }
            Language::Svelte
                if before.ends_with('{') && typed.starts_with(['#', ':', '@', '/']) =>
            {
                self.svelte_block(&mut items, typed);
            }
            // The parts of a component by their name, without the bracket.
            _ if self.is_root()
                && !typed.is_empty()
                && typed.bytes().all(|b| b.is_ascii_alphabetic())
                && before.rsplit('\n').next().is_none_or(|line| line.trim().is_empty()) =>
            {
                for block in vocabulary::blocks(self.language) {
                    Self::add_word(&mut items, block, CompletionItemKind::SNIPPET);
                }
            }
            _ => {}
        }
        items
    }

    fn svelte_block(&self, items: &mut Items, typed: &str) {
        let is_closed = self.after().starts_with('}');
        let before = &self.text[..self.offset as usize - typed.len()];
        let mut open: Vec<&str> = Vec::new();
        for (at, _) in before.match_indices('{') {
            let rest = &before[at + 1..];
            let name =
                |rest: &str| rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
            if let Some(rest) = rest.strip_prefix('#') {
                open.push(&rest[..name(rest)]);
            } else if let Some(rest) = rest.strip_prefix('/') {
                let closed = &rest[..name(rest)];
                if let Some(depth) = open.iter().rposition(|open| *open == closed) {
                    open.truncate(depth);
                }
            }
        }
        if typed.starts_with('/') {
            if let Some(name) = open.last() {
                let end = if is_closed { "" } else { "}" };
                items.push(
                    format!("/{name}"),
                    format!("/{name}{end}"),
                    CompletionItemKind::KEYWORD,
                );
            }
            return;
        }
        for word in vocabulary::SVELTE_BLOCK_TAGS {
            let is_possible = match word.name {
                ":else if" => open.last() == Some(&"if"),
                ":else" => matches!(open.last(), Some(&("if" | "each"))),
                ":then" | ":catch" => open.last() == Some(&"await"),
                _ => true,
            };
            if is_possible && word.name.starts_with(&typed[..1]) {
                let snippet = format!("{}{}", word.snippet, if is_closed { "" } else { "}" });
                Self::add_word(items, word, CompletionItemKind::KEYWORD).snippet(&snippet);
            }
        }
    }
}

impl Workspace {
    pub(crate) fn markup_completion(
        &self,
        document: &Document,
        offset: u32,
        is_space: bool,
        project: Option<&Project>,
    ) -> Result<Items, lsproto::Error> {
        let empty = || self.items(document, offset, offset);
        let Some(language) = Language::from_path(&document.path) else {
            return Ok(empty());
        };
        let text = &*document.text;
        let tree = markup::parse(text, language);
        let place = tree.place(text, offset);
        let in_class = html::parse(text).class_values.iter().any(|value| value.touches(offset));
        if in_class {
            return Ok(self.class_names(document, offset));
        }
        if let Some(Place::Value { element, attribute, value }) = &place
            && tree.elements[*element as usize].attributes[*attribute as usize]
                .name
                .text(text)
                .eq_ignore_ascii_case("style")
            && !is_in_expression(&text[value.start as usize..offset as usize])
        {
            let source = value.text(text);
            if is_space && !source[..(offset - value.start) as usize].trim_end().ends_with(':') {
                return Ok(empty());
            }
            let style = Style {
                sheet: css::parse(source, Dialect::Css),
                source,
                start: value.start,
                dialect: Dialect::Css,
            };
            return Ok(self.style_completion(document, &style, offset, true));
        }
        let is_angular = language == Language::Html && is_angular_template(self, &document.path);
        let request = Request {
            workspace: self,
            document,
            text,
            language,
            is_angular,
            tree,
            offset,
            project,
        };
        Ok(match place {
            Some(Place::Attribute { element, name, has_value }) => {
                request.attributes(element, name, has_value)?
            }
            _ if is_space => empty(),
            Some(Place::Tag(name)) => request.tags(name)?,
            Some(Place::ClosingTag(name)) => request.closing_tag(name),
            Some(Place::Value { element, attribute, value }) => {
                request.value(element, attribute, value)
            }
            Some(Place::Text(word)) => request.text(word),
            None => empty(),
        })
    }
}
