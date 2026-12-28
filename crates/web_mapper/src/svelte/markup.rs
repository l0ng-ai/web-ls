//! Writes the markup of a Svelte component as TypeScript statements.

use tsrs_spanmap::{Feature, Kind};

use super::template::{Attribute, Element, Node, Part, Snippet};
use crate::code::{Code, Span};
use crate::expression::{closers, is_identifier, quoted};

pub struct Generator<'a> {
    pub source: &'a str,
    pub code: Code,
    /// The conditions around the current element, as statements that leave a function if they do not hold.
    guards: Vec<String>,
    counter: u32,
}

/// Elements whose type is not known from their name.
const UNKNOWN: [&str; 3] = ["svelte:component", "svelte:element", "svelte:self"];

impl<'a> Generator<'a> {
    pub fn new(source: &'a str) -> Generator<'a> {
        Generator { source, code: Code::default(), guards: Vec::new(), counter: 0 }
    }

    fn content(&mut self, span: Span) {
        let text = span.text(self.source);
        match closers(text) {
            Some(closers) => {
                self.code.copy(self.source, span, Feature::All);
                // A line comment would hide what follows.
                self.code.push("\n");
                self.code.push(&closers);
            }
            None => self.code.push("undefined"),
        }
    }

    fn expression(&mut self, span: Span) {
        self.code.push("(");
        self.content(span);
        self.code.push(")");
    }

    fn statement(&mut self, span: Span) {
        self.expression(span);
        self.code.push(";\n");
    }

    pub fn nodes(&mut self, nodes: &'a [Node]) {
        for node in nodes {
            self.node(node);
        }
    }

    fn block(&mut self, nodes: &'a [Node]) {
        self.code.push("{\n");
        self.nodes(nodes);
        self.code.push("}\n");
    }

    fn node(&mut self, node: &'a Node) {
        match node {
            Node::Element(element) => self.element(element),
            Node::Text => {}
            Node::Expression(span) => self.statement(*span),
            Node::Const(span) => {
                self.code.push("const ");
                self.content(*span);
                self.code.push(";\n");
            }
            Node::If(branches) => self.condition(branches),
            Node::Each { list, item, index, key, children, otherwise } => {
                self.code.push("for (const ");
                self.binding(*item);
                self.code.push(" of __VLS_each");
                self.expression(*list);
                self.code.push(") {\n");
                if let Some(index) = index {
                    self.code.push("const ");
                    self.binding(Some(*index));
                    self.code.push(" = 0 as number;\n");
                }
                if let Some(key) = key {
                    self.statement(*key);
                }
                self.nodes(children);
                self.code.push("}\n");
                self.block(otherwise);
            }
            Node::Await { promise, pending, then, catch } => {
                self.block(pending);
                self.counter += 1;
                let value = format!("__VLS_value{}", self.counter);
                self.code.push(&format!("const {value} = __VLS_awaited"));
                self.expression(*promise);
                self.code.push(";\n");
                if let Some((binding, children)) = then {
                    self.code.push("{\n");
                    if binding.is_some() {
                        self.code.push("const ");
                        self.binding(*binding);
                        self.code.push(&format!(" = {value};\n"));
                    }
                    self.nodes(children);
                    self.code.push("}\n");
                }
                if let Some((binding, children)) = catch {
                    self.code.push("{\n");
                    if binding.is_some() {
                        self.code.push("const ");
                        self.binding(*binding);
                        self.code.push(" = {} as any;\n");
                    }
                    self.nodes(children);
                    self.code.push("}\n");
                }
            }
            Node::Key(key, children) => {
                self.statement(*key);
                self.block(children);
            }
            Node::Snippet(snippet) => {
                self.code.push("function ");
                self.code.copy(self.source, snippet.name, Feature::All);
                self.snippet(snippet, false);
            }
        }
    }

    /// A pattern that receives a value.
    fn binding(&mut self, span: Option<Span>) {
        match span {
            Some(span)
                if !span.text(self.source).trim().is_empty()
                    && closers(span.text(self.source)).is_some_and(|c| c.is_empty()) =>
            {
                self.code.copy(self.source, span, Feature::All);
            }
            _ => self.code.push("__VLS_unused"),
        }
    }

    /// The parameters and the body of a snippet, as those of a function.
    pub fn snippet(&mut self, snippet: &'a Snippet, is_arrow: bool) {
        self.code.push("(");
        if closers(snippet.parameters.text(self.source)).is_some_and(|c| c.is_empty()) {
            self.code.copy(self.source, snippet.parameters, Feature::All);
        }
        self.code.push(if is_arrow { ") => {\n" } else { ") {\n" });
        for guard in self.guards.clone() {
            self.code.push(&guard);
        }
        self.nodes(&snippet.children);
        self.code.push("return {} as ReturnType<import(\"svelte\").Snippet>;\n}\n");
    }

    fn condition(&mut self, branches: &'a [(Option<Span>, Vec<Node>)]) {
        let depth = self.guards.len();
        let mut previous: Vec<String> = Vec::new();
        for (i, (condition, children)) in branches.iter().enumerate() {
            if i > 0 {
                self.code.push("else ");
            }
            self.guards
                .extend(previous.iter().map(|text| format!("if ({text}\n) return {{}} as any;\n")));
            if let Some(condition) = condition {
                self.code.push("if ");
                self.expression(*condition);
                self.code.push(" ");
                let text = condition.text(self.source);
                if closers(text).is_some_and(|c| c.is_empty()) && !text.trim().is_empty() {
                    self.guards.push(format!("if (!({text}\n)) return {{}} as any;\n"));
                    previous.push(text.to_string());
                }
            }
            self.block(children);
            self.guards.truncate(depth);
            if condition.is_none() {
                break;
            }
        }
    }

    fn element(&mut self, element: &'a Element) {
        let source = self.source;
        let tag = element.tag.text(source);
        if matches!(tag, "script" | "style" | "svelte:options") {
            return;
        }
        let is_component = tag.starts_with(|c: char| c.is_uppercase()) || tag.contains('.');
        self.counter += 1;
        let variable = format!("__VLS_element{}", self.counter);
        self.code.push("{\n");
        if is_component {
            self.code.push(&format!("const {variable} = __VLS_use("));
            self.code.copy(source, element.tag, Feature::All);
            self.code.push(")({} as any, ");
        } else {
            self.code.push(&format!("const {variable} = __VLS_native"));
            if UNKNOWN.contains(&tag) {
                self.code.push("[\"\"](");
            } else {
                self.code.push("[\"");
                self.code.copy(source, element.tag, Feature::Hover);
                self.code.push("\"](");
            }
        }
        self.properties(element, is_component);
        self.code.push(");\n");
        self.directives(element, &variable, is_component);
        for node in &element.children {
            let is_property = is_component && matches!(node, Node::Snippet(_));
            if !is_property {
                self.node(node);
            }
        }
        if let Some(close) = element.close_tag.filter(|_| is_component) {
            self.code.copy(source, close, crate::code::LINK);
            self.code.push(";\n");
        }
        self.code.push("}\n");
    }

    fn property_name(&mut self, name: Span) {
        let quote = if is_identifier(name.text(self.source)) { "" } else { "\"" };
        self.code.push(quote);
        if name.text(self.source).contains(['"', '\\', '\n']) {
            self.code.push("_");
        } else {
            self.code.copy(self.source, name, Feature::All);
        }
        self.code.push(quote);
        self.code.push(": ");
    }

    fn value(&mut self, value: &[Part]) {
        match value {
            [] => self.code.push("\"\""),
            [Part::Expression(span)] => self.expression(*span),
            [Part::Text(span)] => self.code.string(span.text(self.source), *span),
            parts => {
                self.code.push("`");
                for part in parts {
                    match part {
                        Part::Text(_) => self.code.push(" "),
                        Part::Expression(span) => {
                            self.code.push("${");
                            self.content(*span);
                            self.code.push("}");
                        }
                    }
                }
                self.code.push("`");
            }
        }
    }

    /// Writes the attributes as an object.
    fn properties(&mut self, element: &'a Element, is_component: bool) {
        let source = self.source;
        // Problems with the object as a whole, such as a missing property, belong to the tag.
        self.code.mapped("{", element.tag, Kind::ATOM, Feature::None);
        for attribute in &element.attributes {
            match attribute {
                Attribute::Spread(span) => {
                    self.code.push(" ...");
                    self.expression(*span);
                    self.code.push(",");
                }
                Attribute::Shorthand(span) => {
                    self.code.push(" ");
                    if is_identifier(span.text(source)) {
                        self.code.copy(source, *span, Feature::All);
                    } else {
                        self.code.push("...");
                        self.expression(*span);
                    }
                    self.code.push(",");
                }
                Attribute::Attach(_) => {}
                Attribute::Named { name, value } => {
                    let text = name.text(source);
                    let start = name.start as usize;
                    let own = match text.split_once(':') {
                        // Svelte's types have these with their prefix.
                        Some(("on", _)) => {
                            let end = text.find('|').unwrap_or(text.len());
                            Span::new(start, start + end)
                        }
                        Some(("bind", property))
                            if is_component && property != "this"
                                || matches!(
                                    property,
                                    "value" | "checked" | "group" | "files" | "open"
                                ) =>
                        {
                            Span::new(start + 5, start + text.len())
                        }
                        Some((
                            "bind" | "class" | "style" | "use" | "transition" | "in" | "out"
                            | "animate" | "let",
                            _,
                        )) => continue,
                        _ => *name,
                    };
                    self.code.push(" ");
                    self.property_name(own);
                    match value {
                        Some(value) => self.value(value),
                        // `bind:value` is short for `bind:value={value}`.
                        None if text.starts_with("bind:") => {
                            self.code.copy(source, own, Feature::All);
                        }
                        None if text.starts_with("on:") => self.code.push("undefined"),
                        None => self.code.push(if is_component { "true" } else { "{} as any" }),
                    }
                    self.code.push(",");
                }
            }
        }
        if is_component {
            let mut has_children = false;
            for node in &element.children {
                match node {
                    Node::Snippet(snippet) => {
                        self.code.push(" ");
                        self.property_name(snippet.name);
                        self.snippet(snippet, true);
                        self.code.push(",");
                        has_children |= snippet.name.text(source) == "children";
                    }
                    _ => has_children = true,
                }
            }
            let is_written = element
                .children
                .iter()
                .any(|node| matches!(node, Node::Snippet(s) if s.name.text(source) == "children"));
            if has_children && !is_written {
                self.code.push(" children: {} as any,");
            }
        }
        let end = Span { start: element.tag.end, end: element.tag.end };
        self.code.push(" ");
        self.code.mapped("}", end, Kind::ATOM, Feature::None);
    }

    /// The attributes that do something other than set a property.
    fn directives(&mut self, element: &'a Element, variable: &str, is_component: bool) {
        let source = self.source;
        let tag = element.tag.text(source);
        let dom = format!("__VLS_dom({})", quoted(tag));
        for attribute in &element.attributes {
            let (name, value) = match attribute {
                Attribute::Attach(span) => {
                    self.expression(*span);
                    self.code.push(&format!("({dom});\n"));
                    continue;
                }
                Attribute::Named { name, value } => (*name, value),
                _ => continue,
            };
            let text = name.text(source);
            let Some((kind, own)) = text.split_once(':') else {
                continue;
            };
            let length = own.find('|').unwrap_or(own.len());
            let start = name.start as usize + kind.len() + 1;
            let own = Span::new(start, start + length);
            let expression = match value.as_deref() {
                Some([Part::Expression(span)]) => Some(*span),
                _ => None,
            };
            let is_path = own.text(source).split('.').all(is_identifier);
            match kind {
                "bind" if own.text(source) == "this" => {
                    if let Some(span) = expression {
                        self.content(span);
                        let value = if is_component { variable } else { &dom };
                        self.code.push(&format!(" = {value};\n"));
                    }
                }
                "class" | "bind" | "style" => match (value, expression) {
                    (_, Some(span)) => self.statement(span),
                    // `class:name` is short for `class:name={name}`.
                    (None, None) if is_path => {
                        self.code.copy(source, own, Feature::All);
                        self.code.push(";\n");
                    }
                    (Some(value), None) => {
                        self.value(value);
                        self.code.push(";\n");
                    }
                    _ => {}
                },
                "use" | "transition" | "in" | "out" | "animate" if is_path => {
                    self.code.copy(source, own, Feature::All);
                    self.code.push(&format!("({dom}"));
                    if kind == "animate" {
                        self.code.push(", {} as any");
                    }
                    if let Some(span) = expression {
                        self.code.push(", ");
                        self.expression(span);
                    } else if kind == "use" {
                        self.code.push(", {} as any");
                    }
                    self.code.push(");\n");
                }
                "let" if is_path => {
                    self.code.push("const { ");
                    self.code.copy(source, own, Feature::All);
                    if let Some(span) = expression {
                        self.code.push(": ");
                        self.binding(Some(span));
                    }
                    self.code.push(" } = {} as any;\n");
                }
                _ => {}
            }
        }
    }
}
