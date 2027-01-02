//! Writes a template as TypeScript statements that use its expressions the way Vue does.

use tsrs_spanmap::{Feature, Kind};

use super::template::{Attribute, Element, Node};
use crate::code::{Code, LINK, Span};
use crate::expression::{
    camelize, capitalize, closers, is_blank, is_identifier, is_reserved, quoted,
};

/// Generated text to look for names of the component in.
#[derive(Clone, Copy, Debug)]
pub struct Expression {
    pub start: u32,
    pub end: u32,
}

/// The tag of a component. The generated text at `start` is a placeholder for the component.
#[derive(Clone, Copy, Debug)]
pub struct Tag {
    pub start: u32,
    pub end: u32,
    pub span: Span,
    pub close: Option<Span>,
}

/// An element with `ref="name"`.
pub struct TemplateRef<'a> {
    pub name: &'a str,
    pub target: RefTarget<'a>,
    pub is_repeated: bool,
}

pub enum RefTarget<'a> {
    Native(&'a str),
    /// The index of its tag.
    Component(usize),
    Unknown,
}

pub struct Slot {
    pub name: String,
    pub variable: String,
    /// Where the name is written.
    pub span: Option<Span>,
}

pub struct Generator<'a> {
    pub source: &'a str,
    pub code: Code,
    pub expressions: Vec<Expression>,
    pub tags: Vec<Tag>,
    pub slots: Vec<Slot>,
    pub refs: Vec<TemplateRef<'a>>,
    /// The variables that directives such as `v-focus` would have.
    pub directives: Vec<String>,
    /// The text of `<script setup>`.
    pub setup: &'a str,
    pub has_filters: bool,
    /// The conditions around the current element, as statements that leave a function if they do not hold.
    guards: Vec<String>,
    /// The variable of the component whose slots the current children are.
    parent: Option<String>,
    /// The number of `v-for` around the current element, its own included.
    loops: u32,
    counter: u32,
}

pub const PLACEHOLDER: &str = "__VLS_tag";

/// How an attribute is written.
enum Directive<'a> {
    Static,
    /// `:name`, `v-bind:name`; without a name, an object of properties.
    Bind(Option<Argument<'a>>),
    /// `@name`, `v-on:name`; without a name, an object of listeners.
    On(Option<Argument<'a>>),
    Model(Option<Argument<'a>>),
    Slot(Option<Argument<'a>>),
    For,
    If,
    ElseIf,
    Else,
    /// Any other directive that takes an expression.
    Other(Option<Argument<'a>>),
}

#[derive(Clone, Copy)]
struct Argument<'a> {
    text: &'a str,
    span: Span,
    /// `[expression]`
    is_dynamic: bool,
}

fn directive<'a>(source: &'a str, attribute: &Attribute) -> Directive<'a> {
    let name = attribute.name.text(source);
    let start = attribute.name.start as usize;
    let argument = |offset: usize| -> Option<Argument<'a>> {
        let rest = &name[offset..];
        if let Some(inner) = rest.strip_prefix('[') {
            let length = inner.rfind(']').unwrap_or(inner.len());
            let span = Span::new(start + offset + 1, start + offset + 1 + length);
            return Some(Argument { text: &inner[..length], span, is_dynamic: true });
        }
        // Modifiers follow a dot.
        let length = rest.find('.').unwrap_or(rest.len());
        let span = Span::new(start + offset, start + offset + length);
        (length > 0).then(|| Argument { text: &rest[..length], span, is_dynamic: false })
    };
    match name.as_bytes().first() {
        Some(b':') => return Directive::Bind(argument(1)),
        Some(b'@') => return Directive::On(argument(1)),
        Some(b'#') => return Directive::Slot(argument(1)),
        _ => {}
    }
    let Some(rest) = name.strip_prefix("v-") else {
        return Directive::Static;
    };
    let length = rest.find([':', '.']).unwrap_or(rest.len());
    let own = if rest[length..].starts_with(':') { argument(2 + length + 1) } else { None };
    match &rest[..length] {
        "bind" => Directive::Bind(own),
        "on" => Directive::On(own),
        "model" => Directive::Model(own),
        "slot" => Directive::Slot(own),
        "for" => Directive::For,
        "if" => Directive::If,
        "else-if" => Directive::ElseIf,
        "else" => Directive::Else,
        _ => Directive::Other(own),
    }
}

/// The value of `slot-scope`, how version 2 names the parameters of a slot.
fn legacy_scope(source: &str, element: &Element) -> Option<Span> {
    let is_template = element.tag.text(source) == "template";
    let attribute = element.attributes.iter().find(|attribute| {
        let name = attribute.name.text(source);
        name == "slot-scope" || is_template && name == "scope"
    })?;
    attribute.value.filter(|value| {
        let text = value.text(source);
        !text.trim().is_empty() && closers(text).is_some_and(|closers| closers.is_empty())
    })
}

/// The parts of `value | name | name(argument)`; empty if the text has another meaning in version 3.
fn filters(source: &str, span: Span, setup: &str) -> Vec<Span> {
    let text = span.text(source);
    if !text.contains('|') || text.contains("=>") {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let (mut depth, mut quote, mut start) = (0_i32, None, 0);
    let mut parts = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match (quote, bytes[at]) {
            (Some(_), b'\\') => at += 1,
            (Some(open), byte) => quote = (byte != open).then_some(open),
            (None, byte @ (b'"' | b'\'' | b'`')) => quote = Some(byte),
            (None, b'(' | b'[' | b'{') => depth += 1,
            (None, b')' | b']' | b'}') => depth -= 1,
            (None, b'|') if bytes.get(at + 1) == Some(&b'|') => at += 1,
            (None, b'|') if depth == 0 => {
                parts.push(&text[start..at]);
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    if parts.is_empty() || depth != 0 || quote.is_some() {
        return Vec::new();
    }
    parts.push(&text[start..]);
    // `value as A | B` is a type.
    let is_type = parts[0].split_ascii_whitespace().any(|word| matches!(word, "as" | "satisfies"));
    let is_filter = |part: &&str| {
        let part = part.trim();
        let (name, rest) = part.split_at(part.find('(').unwrap_or(part.len()));
        let name = name.trim_end();
        // What the setup names can be a number; a filter is not in its scope.
        let is_own = || {
            setup
                .split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$'))
                .any(|word| word == name)
        };
        // Nothing yet: the name is about to be written.
        name.is_empty() && rest.is_empty()
            || is_identifier(name)
                && !is_own()
                && (rest.is_empty()
                    || rest.ends_with(')')
                        && closers(&rest[1..rest.len() - 1]).is_some_and(|open| open.is_empty()))
    };
    if is_type || parts[0].trim().is_empty() || !parts[1..].iter().all(is_filter) {
        return Vec::new();
    }
    let offset =
        |part: &str| span.start as usize + (part.as_ptr() as usize - text.as_ptr() as usize);
    parts
        .iter()
        .map(|part| Span::new(offset(part), offset(part) + part.len()))
        .map(|part| if part.text(source).trim().is_empty() { part } else { part.trimmed(source) })
        .collect()
}

/// A handler that is a function already, as opposed to statements to run.
fn is_function(text: &str) -> bool {
    let text = text.trim();
    let is_path = text
        .split(['.', '[', ']'])
        .all(|part| is_identifier(part.trim_matches(['\'', '"', '?', '!'])) || part.is_empty())
        && text.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$'));
    let text = text.strip_prefix("async").map_or(text, str::trim_start);
    let arrow = text.find("=>").is_some_and(|arrow| {
        let head = text[..arrow].trim();
        is_identifier(head)
            || head.starts_with('(')
                && closers(head).is_some_and(|c| c.is_empty())
                && !head.contains(';')
    });
    is_path || arrow || text.starts_with("function")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Native,
    Component,
    /// `<component :is>` and names of no known element.
    Unknown,
    Slot,
    Fragment,
}

/// Whether the attribute is the `:is` of `<component>`.
fn is_component_choice(source: &str, attribute: &Attribute) -> bool {
    matches!(
        directive(source, attribute),
        Directive::Bind(Some(argument)) if !argument.is_dynamic && argument.text == "is"
    )
}

/// The property an attribute sets, if its name is known, and what names it.
fn property_of(source: &str, attribute: &Attribute, form: Form) -> Option<(String, Span)> {
    let (name, span) = match directive(source, attribute) {
        Directive::Static => (attribute.name.text(source).to_string(), attribute.name),
        Directive::Bind(Some(argument)) if !argument.is_dynamic => {
            (argument.text.to_string(), argument.span)
        }
        Directive::On(Some(argument)) if !argument.is_dynamic => {
            let name = capitalize(&camelize(argument.text));
            return Some((format!("on{name}"), argument.span));
        }
        Directive::Model(argument) if form != Form::Native => match argument {
            Some(argument) => (argument.text.to_string(), argument.span),
            None => ("modelValue".to_string(), attribute.name),
        },
        _ => return None,
    };
    if form == Form::Slot && name == "name" {
        return None;
    }
    // Vue looks up the camel-case name; `aria-` and `data-` attributes keep theirs.
    let keeps_name = form == Form::Native || name.starts_with("aria-") || name.starts_with("data-");
    Some((if keeps_name { name } else { camelize(&name) }, span))
}

impl<'a> Generator<'a> {
    pub fn new(source: &'a str) -> Generator<'a> {
        Generator {
            source,
            code: Code::default(),
            expressions: Vec::new(),
            tags: Vec::new(),
            slots: Vec::new(),
            refs: Vec::new(),
            directives: Vec::new(),
            setup: "",
            has_filters: false,
            guards: Vec::new(),
            parent: None,
            loops: 0,
            counter: 0,
        }
    }

    fn fresh(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("__VLS_{prefix}{}", self.counter)
    }

    /// Writes `(expression)`. An expression that would break the code around it is left out.
    pub fn expression(&mut self, span: Span) {
        self.code.push("(");
        self.content(span);
        self.code.push(")");
    }

    /// Writes the value of a property. Without one the code is not complete: as in vue-tsc, that is an error.
    fn value(&mut self, span: Span) {
        let text = span.text(self.source);
        let closers = closers(text).filter(|_| is_blank(text));
        let Some(closers) = closers else {
            self.expression(span);
            return;
        };
        self.code.push("(");
        self.code.push(super::CONTEXT);
        self.code.copy(self.source, span, Feature::All);
        if text.contains("//") {
            self.code.push("\n");
        }
        self.code.push(&closers);
        self.code.push(")");
    }

    /// Writes the value of an interpolation or a bound attribute, which can have the filters of version 2.
    fn filtered(&mut self, span: Span) {
        let parts = filters(self.source, span, self.setup);
        let Some((&value, names)) = parts.split_first().filter(|(_, names)| !names.is_empty())
        else {
            self.expression(span);
            return;
        };
        self.has_filters = true;
        for &part in names.iter().rev() {
            let text = part.text(self.source);
            let name = &text[..text.find('(').unwrap_or(text.len())];
            // Completion needs the space where a name will be.
            let is_empty = name.trim().is_empty();
            let length = if is_empty { name.len() } else { name.trim_end().len() };
            let end = part.start + length as u32;
            self.code.push("__VLS_filter(__VLS_filters.");
            self.code.copy(self.source, Span { start: part.start, end }, Feature::All);
            self.code.push(")(");
        }
        self.expression(value);
        for part in names {
            let text = part.text(self.source);
            if let Some(open) = text.find('(') {
                let arguments = Span { start: part.start + open as u32 + 1, end: part.end - 1 };
                if !arguments.text(self.source).trim().is_empty() {
                    self.code.push(", ");
                    self.content(arguments);
                }
            }
            self.code.push(")");
        }
    }

    fn content(&mut self, span: Span) {
        let text = span.text(self.source);
        let Some(closers) = closers(text) else {
            self.code.push("undefined");
            return;
        };
        if is_blank(text) {
            // Completion needs something to complete: a property of the component. What follows makes it an expression;
            // that there is no such property is a problem with generated code only, which is not reported.
            self.code.push(super::CONTEXT);
            self.code.copy(self.source, span, Feature::All);
            self.code.push("\n");
            self.code.push(&closers);
            self.code.push("__VLS_nothing");
            return;
        }
        let start = self.code.len();
        self.code.copy(self.source, span, Feature::All);
        self.expressions.push(Expression { start, end: self.code.len() });
        // A line comment would hide what follows.
        self.code.push("\n");
        self.code.push(&closers);
    }

    /// Writes an expression again, for its effect on types only.
    fn unmapped(&mut self, text: &str) {
        let start = self.code.len();
        self.code.push(text);
        self.expressions.push(Expression { start, end: self.code.len() });
    }

    pub fn nodes(&mut self, nodes: &[Node]) {
        let mut chain: Vec<String> = Vec::new();
        for node in nodes {
            match node {
                Node::Interpolation(span) => {
                    self.filtered(*span);
                    self.code.push(";\n");
                }
                Node::Element(element) => self.conditional(element, &mut chain),
            }
        }
    }

    /// Writes an element with its place in a chain of `v-if`, `v-else-if` and `v-else`.
    fn conditional(&mut self, element: &Element, chain: &mut Vec<String>) {
        if element.attributes.iter().any(|a| a.name.text(self.source) == "v-pre") {
            return;
        }
        // The conditions of the element can use the parameters.
        if let Some(scope) = legacy_scope(self.source, element) {
            chain.clear();
            self.code.push("{\nconst ");
            self.code.copy(self.source, scope, Feature::All);
            match self.parent.clone() {
                Some(parent) => {
                    let name = element.value(self.source, "slot").unwrap_or("default");
                    self.code.push(&format!(" = __VLS_slot({parent}, {});\n", quoted(name)));
                }
                None => self.code.push(" = {} as any;\n"),
            }
            self.branch(element, chain);
            chain.clear();
            self.code.push("}\n");
            return;
        }
        self.branch(element, chain);
    }

    fn branch(&mut self, element: &Element, chain: &mut Vec<String>) {
        let mut condition = None;
        let mut is_else = false;
        for attribute in &element.attributes {
            match directive(self.source, attribute) {
                Directive::If => condition = Some(attribute.value),
                Directive::ElseIf => {
                    condition = Some(attribute.value);
                    is_else = true;
                }
                Directive::Else => is_else = true,
                _ => {}
            }
        }
        if !is_else {
            chain.clear();
        }
        if condition.is_none() && !is_else {
            self.element(element);
            return;
        }
        let depth = self.guards.len();
        let is_chained = is_else && !chain.is_empty();
        if is_chained {
            // The statement before ends with its block, which this continues.
            let ending = self.code.text.trim_end().len();
            self.code.text.truncate(ending);
            self.code.push(" else ");
        }
        self.guards.extend(chain.iter().map(|text| format!("if ({text}\n) return;\n")));
        match condition {
            Some(Some(span))
                if closers(span.text(self.source)).is_some_and(|c| c.is_empty())
                    && !is_blank(span.text(self.source)) =>
            {
                self.code.push("if ");
                self.expression(span);
                let text = span.text(self.source).to_string();
                self.guards.push(format!("if (!({text}\n)) return;\n"));
                chain.push(text);
            }
            Some(Some(span)) => {
                self.code.push("if ");
                self.expression(span);
                chain.push("false".to_string());
            }
            Some(None) => {
                self.code.push("if (true)");
                chain.push("false".to_string());
            }
            None => {}
        }
        self.code.push(" {\n");
        self.element(element);
        self.code.push("}\n");
        self.guards.truncate(depth);
        if condition.is_none() {
            chain.clear();
        }
    }

    fn element(&mut self, element: &Element) {
        let source = self.source;
        let repeated = element
            .attributes
            .iter()
            .find(|attribute| matches!(directive(source, attribute), Directive::For))
            .and_then(|attribute| attribute.value);
        if let Some(value) = repeated {
            self.repetition(value);
            self.loops += 1;
        }
        self.code.push("{\n");
        let parent = self.parent.take();
        let tag = element.tag.text(source);
        let form = match tag {
            "template" => Form::Fragment,
            "slot" => Form::Slot,
            "component" => Form::Unknown,
            _ if is_native(tag) => Form::Native,
            _ => Form::Component,
        };
        // `<template #name="{ item }">` belongs to the component around it.
        if form == Form::Fragment
            && let Some(parent) = &parent
        {
            self.slot_parameters(element, parent);
        }
        if let Some(name) = element.value(source, "ref") {
            let target = match form {
                Form::Native => RefTarget::Native(tag),
                Form::Component => RefTarget::Component(self.tags.len()),
                _ => RefTarget::Unknown,
            };
            self.refs.push(TemplateRef { name, target, is_repeated: self.loops > 0 });
        }
        let mut own = None;
        match form {
            Form::Fragment => self.other_expressions(element, true),
            Form::Native => {
                self.code.push("__VLS_native.");
                self.code.copy(source, element.tag, Feature::Hover);
                self.properties(element, form);
                self.code.push(";\n");
                self.other_expressions(element, false);
            }
            Form::Unknown => {
                // `<component :is="expression">`
                let component = element
                    .attributes
                    .iter()
                    .filter(|attribute| is_component_choice(source, attribute))
                    .find_map(|attribute| attribute.value);
                if let Some(component) = component {
                    let variable = self.fresh("component");
                    self.code.push(&format!("const {variable} = __VLS_use("));
                    self.expression(component);
                    self.code.push(")");
                    own = Some(variable);
                } else {
                    self.code.push("__VLS_unknown");
                }
                self.properties(element, form);
                self.code.push(";\n");
                self.other_expressions(element, false);
            }
            Form::Component => {
                let variable = self.fresh("component");
                self.code.push(&format!("const {variable} = __VLS_use("));
                let start = self.code.len();
                self.code.push(PLACEHOLDER);
                self.tags.push(Tag {
                    start,
                    end: self.code.len(),
                    span: element.tag,
                    close: element.close_tag,
                });
                self.code.push(")");
                self.properties(element, form);
                self.code.push(";\n");
                self.other_expressions(element, false);
                own = Some(variable);
            }
            Form::Slot => {
                let variable = self.fresh("slot");
                self.code.push(&format!("var {variable} = __VLS_same"));
                self.properties(element, form);
                self.code.push(";\n");
                let chosen = element.attributes.iter().find(|attribute| {
                    matches!(directive(source, attribute),
                        Directive::Bind(Some(argument)) if argument.text == "name")
                });
                if let Some(chosen) = chosen {
                    match chosen.value {
                        Some(value) => self.expression(value),
                        None => self.unmapped("name"),
                    }
                    self.code.push(";\n");
                }
                let name = match element.value(source, "name") {
                    Some(name) => Some(name.to_string()),
                    None if chosen.is_some() => None,
                    None => Some("default".to_string()),
                };
                if let Some(name) = name {
                    let span = element.attributes.iter().find_map(|attribute| {
                        attribute.value.filter(|_| attribute.name.text(source) == "name")
                    });
                    self.slots.push(Slot { name, variable, span });
                }
            }
        }
        if let Some(own) = &own {
            self.slot_parameters(element, own);
        }
        // A `<template>` with a condition or a loop still belongs to the same component.
        self.parent = own.or(if form == Form::Fragment { parent.clone() } else { None });
        self.nodes(&element.children);
        self.parent = parent;
        self.loops -= u32::from(repeated.is_some());
        self.code.push("}\n");
    }

    /// `(item, index) in list`
    fn repetition(&mut self, value: Span) {
        let text = value.text(self.source);
        let separator = [" in ", " of ", "\nin ", "\nof "]
            .iter()
            .filter_map(|separator| text.find(separator))
            .min();
        let Some(separator) = separator else {
            // Only the start is written: offer the component's names.
            self.expression(value);
            self.code.push(";\n");
            return;
        };
        let start = value.start as usize;
        let mut alias = Span::new(start, start + separator).trimmed(self.source);
        let list = Span::new(start + separator + 4, value.end as usize);
        let alias_text = alias.text(self.source);
        if alias_text.starts_with('(') && alias_text.ends_with(')') {
            alias = Span { start: alias.start + 1, end: alias.end - 1 };
        }
        if closers(alias.text(self.source)).is_none_or(|closers| !closers.is_empty()) {
            return;
        }
        self.code.push("for (const [");
        self.code.copy(self.source, alias, Feature::All);
        self.code.push("] of __VLS_each");
        self.expression(list);
        self.code.push(") ");
    }

    /// The slot as a property of the component, which finds where it is declared.
    fn slot_link(&mut self, argument: Option<&Argument>, component: &str) {
        if let Some(argument) = argument.filter(|argument| {
            !argument.is_dynamic && !argument.text.contains(['"', '\\', '\n', '\r'])
        }) {
            let is_plain = is_identifier(argument.text);
            let (open, close) = if is_plain { (".", ";\n") } else { ("[\"", "\"];\n") };
            self.code.push(&format!("{component}.$slots{open}"));
            self.code.mapped(argument.text, argument.span, Kind::VERBATIM, LINK);
            self.code.push(close);
        }
    }

    fn slot_parameters(&mut self, element: &Element, component: &str) {
        for attribute in &element.attributes {
            let Directive::Slot(argument) = directive(self.source, attribute) else {
                continue;
            };
            let Some(value) = attribute.value.filter(|value| {
                let text = value.text(self.source);
                !text.trim().is_empty() && closers(text).is_some_and(|closers| closers.is_empty())
            }) else {
                match argument {
                    Some(argument) if argument.is_dynamic => {
                        self.expression(argument.span);
                        self.code.push(";\n");
                    }
                    _ => self.slot_link(argument.as_ref(), component),
                }
                continue;
            };
            self.slot_link(argument.as_ref(), component);
            self.code.push("const ");
            self.code.copy(self.source, value, Feature::All);
            self.code.push(&format!(" = __VLS_slot({component}, "));
            match argument {
                Some(argument) if argument.is_dynamic => self.expression(argument.span),
                Some(argument) => self.code.string(argument.text, argument.span),
                None => self.code.push("\"default\""),
            }
            self.code.push(");\n");
        }
    }

    /// Writes the attributes as the argument of a call.
    fn properties(&mut self, element: &Element, form: Form) {
        let source = self.source;
        self.code.push("(");
        // Problems with the object as a whole, such as a missing property, belong to the tag.
        self.code.mapped("{", element.tag, Kind::ATOM, Feature::None);
        for (index, attribute) in element.attributes.iter().enumerate() {
            let directive = directive(source, attribute);
            match &directive {
                Directive::Bind(None) => {
                    if let Some(value) = attribute.value {
                        self.code.push(" ...");
                        self.value(value);
                        self.code.push(",");
                    }
                    continue;
                }
                Directive::Bind(Some(argument)) | Directive::On(Some(argument))
                    if argument.is_dynamic =>
                {
                    self.code.push(" ...{ [String");
                    self.value(argument.span);
                    self.code.push("]: ");
                    match (&directive, attribute.value) {
                        (Directive::On(_), Some(value)) => self.handler(value),
                        (_, Some(value)) => self.value(value),
                        _ => self.code.push("undefined"),
                    }
                    self.code.push(" },");
                    continue;
                }
                _ => {}
            }
            if form == Form::Unknown && is_component_choice(source, attribute) {
                continue;
            }
            let Some((name, span)) = property_of(source, attribute, form) else {
                continue;
            };
            // Of several with one name, such as `class` and `:class`, the last is the property.
            // Vue joins the classes and the styles, so an object with more of them replaces none.
            let is_joined = matches!(name.as_str(), "class" | "style");
            let is_repeated = element.attributes[index + 1..].iter().any(|later| {
                property_of(source, later, form).is_some_and(|(other, _)| other == name)
                    || is_joined && matches!(self::directive(source, later), Directive::Bind(None))
            });
            self.code.push(if is_repeated { " ...{ " } else { " " });
            self.property_name(&name, span);
            self.code.push(": ");
            match (&directive, attribute.value) {
                (Directive::Static, Some(value)) => self.code.string(value.text(source), value),
                (Directive::Static, None) if form == Form::Native => self.code.push("{} as any"),
                (Directive::Static, None) => self.code.push("true"),
                (Directive::On(_), Some(value)) => self.handler(value),
                (Directive::On(_), None) => self.code.push("() => {}"),
                (Directive::Bind(_), Some(value)) if !is_blank(value.text(source)) => {
                    self.filtered(value);
                }
                (_, Some(value)) => self.value(value),
                // `:name` is short for `:name="name"`.
                (_, None) => {
                    let start = self.code.len();
                    let variable = camelize(span.text(source));
                    if is_reserved(&variable) {
                        self.code.push(super::CONTEXT);
                        self.code.copy(source, span, Feature::All);
                    } else if variable == span.text(source) && is_identifier(&variable) {
                        self.code.copy(source, span, Feature::All);
                        self.expressions.push(Expression { start, end: self.code.len() });
                    } else if is_identifier(&variable) {
                        self.unmapped(&variable);
                    } else {
                        self.code.push("undefined");
                    }
                }
            }
            self.code.push(if is_repeated { " }," } else { "," });
        }
        let end = Span { start: element.tag.end, end: element.tag.end };
        self.code.push(" ");
        self.code.mapped("}", end, Kind::ATOM, Feature::None);
        self.code.push(")");
    }

    fn property_name(&mut self, name: &str, span: Span) {
        let written = span.text(self.source);
        let (kind, features) = if written == name {
            (Kind::VERBATIM, Feature::All)
        } else if camelize(written) == name {
            // The language server writes a new name in the same form.
            (Kind::ALIAS, Feature::All)
        } else {
            (Kind::ALIAS, Feature::All.difference(Feature::Rename))
        };
        let quote = if is_identifier(name) { "" } else { "\"" };
        self.code.push(quote);
        self.code.mapped(name, span, kind, features);
        self.code.push(quote);
    }

    fn handler(&mut self, value: Span) {
        let text = value.text(self.source);
        if text.trim().is_empty() || is_function(text) {
            self.expression(value);
            return;
        }
        let guards = self.guards.clone();
        // An event without arguments takes this, too.
        self.code.push("(...[$event]) => {\n");
        for guard in &guards {
            self.unmapped(guard);
        }
        self.content(value);
        self.code.push("}");
    }

    /// The expressions of directives that are not properties.
    fn other_expressions(&mut self, element: &Element, is_fragment: bool) {
        for attribute in &element.attributes {
            let directive = directive(self.source, attribute);
            if let Directive::Other(argument) = directive {
                let name = attribute.name.text(self.source).split([':', '.']).next();
                self.directives.extend(name.map(camelize));
                if let Some(argument) = argument.filter(|argument| argument.is_dynamic) {
                    self.expression(argument.span);
                    self.code.push(";\n");
                }
            }
            let Some(value) = attribute.value else {
                continue;
            };
            let is_other = match directive {
                Directive::Other(_) | Directive::On(None) => true,
                Directive::Model(_) => is_native(element.tag.text(self.source)),
                Directive::Bind(_) => is_fragment,
                _ => false,
            };
            if is_other {
                if matches!(directive, Directive::Bind(_)) {
                    self.value(value);
                } else {
                    self.expression(value);
                }
                self.code.push(";\n");
            }
        }
    }
}

/// The elements of HTML and SVG that can be written in a template.
pub fn is_native(tag: &str) -> bool {
    const ELEMENTS: &str = " a abbr address area article aside audio b base bdi bdo blockquote body br button canvas \
caption cite code col colgroup data datalist dd del details dfn dialog div dl dt em embed fieldset figcaption figure \
footer form h1 h2 h3 h4 h5 h6 head header hgroup hr html i iframe img input ins kbd label legend li link main map mark \
menu meta meter nav noscript object ol optgroup option output p param picture pre progress q rp rt ruby s samp script \
search section select small source span strong style sub summary sup table tbody td textarea tfoot th thead time title \
tr track u ul var video wbr \
animate animateMotion animateTransform circle clipPath defs desc ellipse feBlend feColorMatrix feComponentTransfer \
feComposite feConvolveMatrix feDiffuseLighting feDisplacementMap feDistantLight feDropShadow feFlood feFuncA feFuncB \
feFuncG feFuncR feGaussianBlur feImage feMerge feMergeNode feMorphology feOffset fePointLight feSpecularLighting \
feSpotLight feTile feTurbulence filter foreignObject g image line linearGradient marker mask metadata mpath path \
pattern polygon polyline radialGradient rect set stop svg switch symbol text textPath tspan use view ";
    ELEMENTS.split_ascii_whitespace().any(|element| element == tag)
}
