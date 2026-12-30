//! Angular templates, in files of their own or in the component's decorator.
//!
//! The generated module has a class that extends the component's, so that the template's expressions can be written as
//! uses of `this`, those of protected members included. For a template in a
//! file of its own the component is found by the names Angular's style guide gives them: `user-list.html` belongs to
//! `UserList` in `user-list.ts`, `user-list.component.html` to `UserListComponent` in `user-list.component.ts`. Under
//! any other name every expression has the type `any`.

use std::fmt::Write as _;

use tsrs_ast::{Kind as SyntaxKind, Node as SyntaxNode, SourceFile};
use tsrs_core::{P, ScriptKind, tspath};
use tsrs_scanner::get_token_pos_of_node;
use tsrs_spanmap::{Feature, Kind};

use crate::angular_types::{self, interface, is_name, lookup};
use crate::code::{Code, Edit, Piece, Span};
use crate::expression::{camelize, capitalize, closers, is_identifier, quoted};
use crate::scope::free_names;
use crate::{Output, with_syntax_tree};

const HELPERS: &str = "\
type __VLS_Any<T> = 0 extends 1 & T ? true : false;
declare function __VLS_truthy<T>(value: T): T extends null | undefined | false | 0 | \"\" ? never : T;
type __VLS_Event<K extends string> = K extends keyof HTMLElementEventMap ? HTMLElementEventMap[K] : any;
declare function __VLS_dom<K extends string>(tag: K): K extends keyof HTMLElementTagNameMap ? HTMLElementTagNameMap[K] : any;
declare function __VLS_each<T>(list: T): __VLS_Any<T> extends true ? any[] : NonNullable<T> extends Iterable<infer U> ? U[] : any[];
type __VLS_Common = typeof import(\"@angular/common\");
type __VLS_Pipe<K extends string> = __VLS_Common extends { [P in K]: new (...args: any) => { transform: infer F } } ? F : any;
declare function __VLS_pipe_after<T>(): <R>(result: R) => __VLS_Any<T> extends true ? any : R;
";

/// Those that return what is in the value, which for `any` the checker takes for `unknown`.
const GENERIC_PIPES: [&str; 3] = ["async", "keyvalue", "slice"];

/// The pipes of `@angular/common` and their classes.
const PIPES: &[(&str, &str)] = &[
    ("async", "AsyncPipe"),
    ("currency", "CurrencyPipe"),
    ("date", "DatePipe"),
    ("i18nPlural", "I18nPluralPipe"),
    ("i18nSelect", "I18nSelectPipe"),
    ("json", "JsonPipe"),
    ("keyvalue", "KeyValuePipe"),
    ("lowercase", "LowerCasePipe"),
    ("number", "DecimalPipe"),
    ("percent", "PercentPipe"),
    ("slice", "SlicePipe"),
    ("titlecase", "TitleCasePipe"),
    ("uppercase", "UpperCasePipe"),
];

const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

const BLOCKS: [&str; 13] = [
    "if",
    "else if",
    "else",
    "for",
    "empty",
    "switch",
    "case",
    "default",
    "defer",
    "placeholder",
    "loading",
    "error",
    "let",
];

/// Nesting beyond this is read as if it were flat.
const MAX_DEPTH: usize = 200;

pub fn generate(file_name: &str, source: &str) -> Output {
    let base = &*tspath::get_base_file_name(file_name);
    let module = base.strip_suffix(".html").unwrap_or(base);
    let class = capitalize(&camelize(&module.replace('.', "-")));
    translate(file_name, source, 0, module, &[&class, &format!("{class}Component"), "default"])
}

/// Translates the templates written in `@Component({ template: `...` })`, for exported classes.
pub fn inline(file: P<SourceFile>) -> Vec<Output> {
    let source = file.text();
    let base = &*tspath::get_base_file_name(file.file_name());
    let Some(module) = base.strip_suffix(".ts") else {
        return Vec::new();
    };
    if file.is_declaration_file()
        || memchr::memmem::find(source.as_bytes(), b"@Component").is_none()
    {
        return Vec::new();
    }
    let mut result = Vec::new();
    for class in file.statements().nodes() {
        if class.kind() != SyntaxKind::ClassDeclaration {
            continue;
        }
        let Some(name) = class.name() else {
            continue;
        };
        let is_default =
            class.modifier_nodes().iter().any(|node| node.kind() == SyntaxKind::DefaultKeyword);
        for template in class.modifier_nodes().iter().filter_map(|&node| template_of(node)) {
            let end = template.end().source_offset().unwrap_or_default() as usize - 1;
            let start = get_token_pos_of_node(template, file, false) as usize + 1;
            // With escapes the string's text is not the source's; an unterminated one is still being written.
            let is_plain = start <= end
                && !source[start..end].contains('\\')
                && source.as_bytes()[start - 1] == source.as_bytes()[end];
            if is_plain {
                result.push(translate(
                    file.file_name(),
                    &source[..end],
                    start,
                    module,
                    // `export default class` has no other name for other modules.
                    &[if is_default { "default" } else { name.text() }],
                ));
            }
        }
    }
    result
}

/// The string in `@Component({ template: "..." })`.
fn template_of(decorator: P<SyntaxNode>) -> Option<P<SyntaxNode>> {
    if decorator.kind() != SyntaxKind::Decorator {
        return None;
    }
    let call = decorator.as_decorator().expression;
    if call.kind() != SyntaxKind::CallExpression
        || call.expression().is_none_or(|callee| {
            callee.kind() != SyntaxKind::Identifier || callee.text() != "Component"
        })
    {
        return None;
    }
    let options = call.arguments().first()?;
    if options.kind() != SyntaxKind::ObjectLiteralExpression {
        return None;
    }
    options
        .properties()
        .iter()
        .filter(|property| {
            property.kind() == SyntaxKind::PropertyAssignment
                && property.name().is_some_and(|name| {
                    name.kind() == SyntaxKind::Identifier && name.text() == "template"
                })
        })
        .find_map(|property| property.initializer())
        .filter(|value| {
            matches!(
                value.kind(),
                SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral
            )
        })
}

/// Translates the template from `start` to the end of `source`. The component is the first of `classes` that the
/// module exports.
fn translate(
    file_name: &str,
    source: &str,
    start: usize,
    module: &str,
    classes: &[&str],
) -> Output {
    let nodes = Parser { source, pos: start, open: Vec::new() }.parse();
    let mut writer = Writer {
        source,
        code: Code::default(),
        expressions: Vec::new(),
        guards: Vec::new(),
        declared: Vec::new(),
    };
    writer.code.push(HELPERS);
    writer.code.push(angular_types::HELPERS);
    for (name, pipe) in PIPES {
        let _ =
            writeln!(writer.code.text, "declare const __VLS_pipe_{name}: __VLS_Pipe<\"{pipe}\">;");
    }
    let helpers = writer.code.text.len();
    let mut class = "string extends keyof __VLS_Module ? any : ".to_string();
    for name in classes {
        let _ = write!(class, "__VLS_Module extends {{ {name}: infer C }} ? C : ");
    }
    let _ = write!(
        writer.code.text,
        "type __VLS_Module = typeof import({});\n\
         declare const __VLS_Class: {class}any;\n\
         abstract class Template extends __VLS_Class {{\n__VLS_template() {{\nlet __VLS_condition;\n",
        // NodeNext ESM requires the runtime extension even in a type query.
        quoted(&format!("./{module}.js"))
    );
    writer.view(&nodes);
    writer.code.push("}\n}\nexport {};\n");
    let Writer { code, expressions, .. } = writer;

    let edits = with_syntax_tree(file_name, &code.text, ".ts", ScriptKind::TS, |file| {
        let mut edits = Vec::new();
        let body = file
            .statements()
            .nodes()
            .iter()
            .filter(|statement| statement.kind() == SyntaxKind::ClassDeclaration)
            .find_map(|class| class.members().first().and_then(|member| member.body()));
        let Some(body) = body else {
            return edits;
        };
        free_names(body, &mut |free| {
            let name = free.node.text();
            let end = free.node.end().source_offset().unwrap_or_default();
            let start = end - (name.len() as u32).min(end);
            let index = expressions.partition_point(|expression| expression.1 < end);
            let is_written = expressions.get(index).is_some_and(|e| e.0 <= start);
            if !is_written
                || matches!(name, "undefined" | "$any" | "$event")
                || name.starts_with("__VLS_pipe_")
            {
                return;
            }
            // What precedes the name also maps the cursor at its start. The space keeps that off `this`, which cannot
            // be renamed.
            let mut pieces = vec![Piece::Text(" ".to_string())];
            if free.is_shorthand {
                pieces.push(Piece::Text(format!("{name}: ")));
            }
            match code.source_of(start, end) {
                Some((span, features)) => {
                    // A problem with the whole expression starts here.
                    pieces.push(Piece::Source {
                        text: "this.".to_string(),
                        span: Span { start: span.start, end: span.start },
                        kind: Kind::ATOM,
                        features: Feature::None,
                    });
                    pieces.push(Piece::Source {
                        text: name.to_string(),
                        span,
                        kind: Kind::VERBATIM,
                        features,
                    });
                }
                None => pieces.push(Piece::Text(format!("this.{name}"))),
            }
            edits.push(Edit { start, end, pieces });
        });
        edits
    });
    Output {
        code: code.edited(edits).without_unused(helpers),
        extension: ".ts",
        is_checked: true,
        scripts: Vec::new(),
    }
}

struct Element {
    tag: Span,
    /// Names, and values without their quotes.
    attributes: Vec<(Span, Option<Span>)>,
    children: Vec<Node>,
}

enum Node {
    Element(Element),
    Interpolation(Span),
    /// `@name (parameters) { ... }`
    Block {
        name: &'static str,
        parameters: Option<Span>,
        children: Vec<Node>,
    },
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    /// The elements around the position, and `{` for blocks.
    open: Vec<&'a str>,
}

impl<'a> Parser<'a> {
    fn parse(mut self) -> Vec<Node> {
        let mut result = Vec::new();
        while self.pos < self.source.len() {
            self.nodes(&mut result);
            // What stopped it has nothing to close here.
            if self.pos < self.source.len() {
                self.pos += 1;
            }
        }
        result
    }

    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn find(&self, needle: &str) -> usize {
        self.rest().find(needle).map_or(self.source.len(), |found| self.pos + found)
    }

    fn children(&mut self, name: &'a str) -> Vec<Node> {
        let mut result = Vec::new();
        if self.open.len() < MAX_DEPTH {
            self.open.push(name);
            self.nodes(&mut result);
            self.open.pop();
        }
        result
    }

    fn nodes(&mut self, result: &mut Vec<Node>) {
        while self.pos < self.source.len() {
            self.pos =
                self.rest().find(['<', '{', '}', '@']).map_or(self.source.len(), |n| self.pos + n);
            let rest = self.rest();
            if rest.starts_with("<!--") {
                self.pos = (self.find("-->") + 3).min(self.source.len());
            } else if let Some(after) = rest.strip_prefix("</") {
                let length = after.find(is_tag_end).unwrap_or(after.len());
                if self.open.contains(&&after[..length]) {
                    return;
                }
                self.pos = (self.find(">") + 1).min(self.source.len());
            } else if rest.starts_with("{{") {
                let start = self.pos + 2;
                let end = self.find("}}").max(start.min(self.source.len()));
                result.push(Node::Interpolation(Span::new(start.min(end), end)));
                self.pos = (end + 2).min(self.source.len());
            } else if rest.starts_with('}') && self.open.contains(&"{") {
                return;
            } else if rest[1.min(rest.len())..].starts_with(|c: char| c.is_ascii_alphabetic())
                && rest.starts_with('<')
            {
                self.pos += 1;
                let element = self.element();
                result.push(Node::Element(element));
            } else if rest.starts_with('@') {
                self.pos += 1;
                self.block(result);
            } else if !rest.is_empty() {
                self.pos += 1;
            }
        }
    }

    fn skip_whitespace(&mut self) {
        self.pos += self.rest().len() - self.rest().trim_start().len();
    }

    fn block(&mut self, result: &mut Vec<Node>) {
        let rest = self.rest();
        // Longer names first: `else if` starts with `else`.
        let name = BLOCKS.iter().copied().find(|name| {
            rest.strip_prefix(name)
                .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()))
        });
        let Some(name) = name else {
            return;
        };
        let start = self.pos;
        self.pos += name.len();
        if name == "let" {
            // `@let name = expression;`
            let end = self.find(";");
            result.push(Node::Block {
                name,
                parameters: Some(Span::new(self.pos, end)),
                children: Vec::new(),
            });
            self.pos = end;
            return;
        }
        self.skip_whitespace();
        let mut parameters = None;
        if self.rest().starts_with('(') {
            let from = self.pos + 1;
            let end = closing_parenthesis(self.source, from);
            parameters = Some(Span::new(from, end));
            self.pos = (end + 1).min(self.source.len());
            self.skip_whitespace();
        }
        if !self.rest().starts_with('{') {
            // Text that looks like one, or one still being written.
            if parameters.is_none() {
                self.pos = start;
                return;
            }
            result.push(Node::Block { name, parameters, children: Vec::new() });
            return;
        }
        self.pos += 1;
        let children = self.children("{");
        if self.rest().starts_with('}') {
            self.pos += 1;
        }
        result.push(Node::Block { name, parameters, children });
    }

    fn element(&mut self) -> Element {
        let start = self.pos;
        let length = self.rest().find(is_tag_end).unwrap_or(self.rest().len());
        let tag = Span::new(start, start + length);
        let name = tag.text(self.source);
        self.pos += length;
        let mut attributes = Vec::new();
        let is_closed = self.attributes(&mut attributes);
        let mut element = Element { tag, attributes, children: Vec::new() };
        if is_closed || VOID_ELEMENTS.contains(&name) {
            return element;
        }
        if matches!(name, "script" | "style" | "textarea") {
            self.pos = self.find(&format!("</{name}"));
        } else {
            element.children = self.children(name);
        }
        let is_own = self
            .rest()
            .strip_prefix("</")
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(is_tag_end));
        // Another closing tag ends this element, too, and is left for the one it names.
        if is_own {
            self.pos = (self.find(">") + 1).min(self.source.len());
        }
        element
    }

    fn attributes(&mut self, result: &mut Vec<(Span, Option<Span>)>) -> bool {
        loop {
            self.skip_whitespace();
            let rest = self.rest();
            if rest.starts_with("/>") {
                self.pos += 2;
                return true;
            }
            if rest.starts_with('>') {
                self.pos += 1;
                return false;
            }
            if rest.is_empty() || rest.starts_with('<') {
                return false;
            }
            let length = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '<'))
                .unwrap_or(rest.len());
            let is_closing = rest[..length].ends_with('/') && rest[length..].starts_with('>');
            let length = length - usize::from(is_closing);
            if length == 0 {
                self.pos += 1;
                continue;
            }
            let name = Span::new(self.pos, self.pos + length);
            self.pos += length;
            let after_name = self.pos;
            self.skip_whitespace();
            if !self.rest().starts_with('=') {
                self.pos = after_name;
                result.push((name, None));
                continue;
            }
            self.pos += 1;
            self.skip_whitespace();
            let rest = self.rest();
            let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''));
            let value = if let Some(quote) = quote {
                let start = self.pos + 1;
                let end = rest[1..].find(quote).map_or(self.source.len(), |n| start + n);
                self.pos = (end + 1).min(self.source.len());
                Span::new(start, end)
            } else {
                let length =
                    rest.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(rest.len());
                let start = self.pos;
                self.pos += length;
                Span::new(start, self.pos)
            };
            result.push((name, Some(value)));
        }
    }
}

fn is_tag_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, '>' | '/' | '<')
}

/// Where the parenthesis that `from` is in closes.
fn closing_parenthesis(source: &str, from: usize) -> usize {
    let mut pos = from;
    let mut depth = 0_i32;
    let bytes = source.as_bytes();
    while pos < bytes.len() {
        match bytes[pos] {
            b'(' => depth += 1,
            b')' if depth == 0 => return pos,
            b')' => depth -= 1,
            quote @ (b'"' | b'\'' | b'`') => {
                match memchr::memchr2(quote, b'\n', &bytes[pos + 1..]) {
                    Some(length) if bytes[pos + 1 + length] == quote => pos += length + 1,
                    _ => {}
                }
            }
            _ => {}
        }
        pos += 1;
    }
    source.len()
}

struct Writer<'a> {
    source: &'a str,
    code: Code,
    /// Generated ranges to look for names of the component in.
    expressions: Vec<(u32, u32)>,
    /// The conditions around the position, as statements that leave a function if they do not hold, and how many names
    /// were declared before them.
    guards: Vec<(String, usize)>,
    /// The names that the blocks around the position declare.
    declared: Vec<&'a str>,
}

impl Writer<'_> {
    fn copy(&mut self, span: Span) {
        let start = self.code.len();
        let mut from = span.start as usize;
        for name in keyword_names(span.text(self.source)) {
            let at = span.start as usize + name;
            self.code.copy(self.source, Span::new(from, at), Feature::All);
            self.code.push("this.");
            from = at;
        }
        self.code.copy(self.source, Span::new(from, span.end as usize), Feature::All);
        self.expressions.push((start, self.code.len()));
    }

    /// Writes `(expression)`. One that would break the code around it is left out.
    fn expression(&mut self, span: Span) {
        self.code.push("(");
        self.content(span);
        self.code.push(")");
    }

    fn statement(&mut self, span: Span) {
        self.expression(span);
        self.code.push(";\n");
    }

    fn content(&mut self, span: Span) {
        self.content_with(span, true);
    }

    /// In handlers and `track` Angular has no pipes: a `|` stays what it is, which is an error, too.
    fn content_with(&mut self, span: Span, has_pipes: bool) {
        let text = span.text(self.source);
        match closers(text) {
            None => self.code.push("undefined"),
            Some(_) if text.trim().is_empty() => {
                // Completion needs something to complete: a member of the component.
                self.code.push("this.");
                self.code.copy(self.source, span, Feature::All);
            }
            Some(closers) => {
                if closers.is_empty() && has_pipes {
                    self.piped(&pipes_of(self.source, span));
                } else {
                    self.copy(span);
                }
                self.code.push("\n");
                self.code.push(&closers);
            }
        }
    }

    /// Copies an expression. `value | name: argument` in it calls the pipe's function.
    fn piped(&mut self, expression: &Expression) {
        let mut from = expression.span.start;
        for pipe in &expression.pipes {
            if from < pipe.span.start {
                self.copy(Span { start: from, end: pipe.span.start });
            }
            from = pipe.span.end;
            let name = pipe.name.text(self.source);
            // A problem with what the pipe returns is one with the whole of it.
            let whole = pipe.span.trimmed(self.source);
            let start = Span { start: whole.start, end: whole.start };
            let end = Span { start: whole.end, end: whole.end };
            // Keeps the cursor at the start of the value off the call.
            self.code.push(" ");
            let after = pipe_before(self.source, pipe);
            if let Some(name) = after {
                let helper = format!("__VLS_pipe_after<{}>()(", lookup("Pipe", name));
                self.code.mapped(&helper, start, Kind::ATOM, Feature::None);
                self.code.push(" ");
            }
            if PIPES.iter().any(|(pipe, _)| *pipe == name) {
                self.code.mapped("__VLS_pipe_", start, Kind::ATOM, Feature::None);
                self.code.copy(self.source, pipe.name, Feature::Hover);
            } else {
                self.code.mapped("(", start, Kind::ATOM, Feature::None);
                self.code.push(&format!(
                    "{{}} as __VLS_Transform<{}>",
                    lookup("Pipe", if is_identifier(name) { name } else { "" })
                ));
                self.code.mapped(")", pipe.name, Kind::ATOM, Feature::None);
            }
            self.code.push("(");
            self.piped(&pipe.value);
            for argument in &pipe.arguments {
                self.code.push(", ");
                self.piped(argument);
            }
            self.code.mapped(")", end, Kind::ATOM, Feature::None);
            if after.is_some() {
                self.code.mapped(")", end, Kind::ATOM, Feature::None);
            }
        }
        if from < expression.span.end || expression.pipes.is_empty() {
            self.copy(Span { start: from, end: expression.span.end });
        }
    }

    /// The code of a whole expression, to repeat it without a place in the source.
    fn repeated(&mut self, span: Span) -> Option<String> {
        let text = span.text(self.source);
        if text.trim().is_empty() || !closers(text)?.is_empty() {
            return None;
        }
        let code = std::mem::take(&mut self.code);
        let count = self.expressions.len();
        self.piped(&pipes_of(self.source, span));
        self.expressions.truncate(count);
        Some(std::mem::replace(&mut self.code, code).text)
    }

    /// The parts of a block's parameters or a directive's value.
    fn statements_of(&self, span: Option<Span>) -> Vec<Span> {
        span.map_or_else(Vec::new, |span| split_top_level(self.source, span, b';'))
    }

    /// Writes `const name`.
    fn declare(&mut self, name: Span) {
        self.code.push("const ");
        self.code.copy(self.source, name, Feature::All);
        self.declared.push(name.text(self.source));
    }

    /// Writes the contents of a view: an element's `#name` can be used anywhere in it.
    fn view(&mut self, nodes: &[Node]) {
        self.references(nodes);
        self.nodes(nodes);
    }

    fn references(&mut self, nodes: &[Node]) {
        for node in nodes {
            let Node::Element(element) = node else {
                continue;
            };
            let tag = element.tag.text(self.source);
            let is_own_view = tag == "ng-template"
                || element
                    .attributes
                    .iter()
                    .any(|(name, _)| name.text(self.source).starts_with('*'));
            for &(name, value) in &element.attributes {
                let text = name.text(self.source);
                let variable = Span { start: name.start + 1, end: name.end };
                // Inside a view of its own the element's name is not visible here, unlike a template's.
                if !text.starts_with('#')
                    || !is_identifier(&text[1..])
                    || is_own_view && tag != "ng-template"
                {
                    continue;
                }
                self.declare(variable);
                let is_element = value.is_none() && !tag.contains('-');
                self.code.push(&if is_element {
                    format!(" = __VLS_dom({});\n", quoted(tag))
                } else {
                    " = {} as any;\n".to_string()
                });
            }
            if !is_own_view {
                self.references(&element.children);
            }
        }
    }

    fn nodes(&mut self, nodes: &[Node]) {
        // The conditions before an `@else`.
        let mut chain: Vec<String> = Vec::new();
        for node in nodes {
            match node {
                Node::Interpolation(span) => self.statement(*span),
                Node::Element(element) => self.element(element),
                Node::Block { name, parameters, children } => {
                    self.block(name, *parameters, children, &mut chain);
                }
            }
        }
    }

    fn block(
        &mut self,
        name: &str,
        parameters: Option<Span>,
        children: &[Node],
        chain: &mut Vec<String>,
    ) {
        let declared = self.declared.len();
        match name {
            "let" => {
                let Some(span) = parameters else {
                    return;
                };
                let text = span.text(self.source);
                if let Some(equals) = text.find('=') {
                    let start = span.start as usize;
                    let variable = Span::new(start, start + equals).trimmed(self.source);
                    if is_identifier(variable.text(self.source)) {
                        self.declare(variable);
                        self.code.push(" = ");
                        self.statement(Span::new(start + equals + 1, span.end as usize));
                    }
                }
            }
            "if" | "else if" | "else" => {
                if name == "if" {
                    chain.clear();
                } else if !chain.is_empty() {
                    self.code.push("else ");
                }
                let depth = self.guards.len();
                let at = self.declared.len();
                self.guards
                    .extend(chain.iter().map(|text| (format!("if ({text}\n) return;\n"), at)));
                let parts = parameters.map(|span| split_top_level(self.source, span, b';'));
                let condition = parts.as_ref().and_then(|parts| parts.first().copied());
                if let Some(condition) = condition.filter(|_| name != "else") {
                    self.condition(condition);
                    let text = self.repeated(condition);
                    if let Some(text) = &text {
                        self.guards
                            .push((format!("if (!({text}\n)) return;\n"), self.declared.len()));
                    }
                    chain.push(text.unwrap_or_else(|| "false".to_string()));
                } else if name != "else" {
                    self.code.push("if (true) ");
                    chain.push("false".to_string());
                }
                self.code.push("{\n");
                // `@if (value; as name)`
                for part in parts.iter().flatten().skip(1) {
                    let part = part.trimmed(self.source);
                    if let (Some(alias), Some(condition)) =
                        (part.text(self.source).strip_prefix("as "), condition)
                    {
                        let start = part.end as usize - alias.trim_start().len();
                        self.alias(Span::new(start, part.end as usize), condition);
                    }
                }
                self.view(children);
                self.code.push("}\n");
                self.guards.truncate(depth);
                if name == "else" {
                    chain.clear();
                }
            }
            "for" => {
                let parts = self.statements_of(parameters);
                let head = parts.first().copied();
                self.each(head, " of ");
                self.code.push("{\n");
                for name in ["$index", "$count"] {
                    self.code.push(&format!("const {name} = 0 as number;\n"));
                    self.declared.push(name);
                }
                for name in ["$first", "$last", "$even", "$odd"] {
                    self.code.push(&format!("const {name} = false as boolean;\n"));
                    self.declared.push(name);
                }
                for part in parts.iter().skip(1) {
                    let part = part.trimmed(self.source);
                    let text = part.text(self.source);
                    if text.starts_with("track") {
                        let key = Span::new(part.start as usize + 5, part.end as usize);
                        self.code.push("(");
                        self.content_with(key, false);
                        self.code.push(");\n");
                    } else if text.starts_with("let ") {
                        // `let i = $index, isLast = $last`
                        let list = Span::new(part.start as usize + 4, part.end as usize);
                        for declaration in split_top_level(self.source, list, b',') {
                            self.declaration(declaration);
                        }
                    }
                }
                self.view(children);
                self.code.push("}\n");
            }
            "switch" => {
                self.code.push("switch ");
                match parameters {
                    Some(span) => self.expression(span),
                    None => self.code.push("(0 as any)"),
                }
                self.code.push(" {\n");
                self.nodes(children);
                self.code.push("}\n");
            }
            "case" | "default" => {
                // Outside of a `@switch` it is text that is still being written.
                if name == "case" {
                    self.code.push("case ");
                    match parameters {
                        Some(span) => self.content(span),
                        None => self.code.push("0 as any"),
                    }
                } else {
                    self.code.push("default");
                }
                self.code.push(": {\n");
                self.view(children);
                self.code.push("break;\n}\n");
            }
            _ => {
                // `@defer (when condition)`
                for part in self.statements_of(parameters) {
                    let part = part.trimmed(self.source);
                    if part.text(self.source).starts_with("when ") {
                        self.statement(Span::new(part.start as usize + 5, part.end as usize));
                    }
                }
                self.code.push("{\n");
                self.view(children);
                self.code.push("}\n");
            }
        }
        if name != "let" {
            self.declared.truncate(declared);
        }
    }

    /// Writes `if (condition)`. A condition with pipes goes through a variable, so that its name can have its type.
    fn condition(&mut self, condition: Span) {
        self.code.push("if (");
        if has_pipe(condition.text(self.source)) {
            self.code.push("__VLS_condition = ");
        }
        self.expression(condition);
        self.code.push(") ");
    }

    /// Declares the name of a condition's value, in the block that depends on it.
    fn alias(&mut self, name: Span, value: Span) {
        if !is_identifier(name.text(self.source)) {
            return;
        }
        self.declare(name);
        let text = value.text(self.source);
        if has_pipe(text) {
            self.code.push(" = __VLS_condition;\n");
        } else {
            // Written again: a name in it is narrowed here, and the function does so for a call.
            self.code.push(" = __VLS_truthy(");
            let start = self.code.len();
            self.code.push(&format!("{}\n", escaped(text)));
            self.expressions.push((start, self.code.len()));
            self.code.push(");\n");
        }
    }

    /// `name = value` of a loop's variables, or `name`.
    fn declaration(&mut self, span: Span) {
        let text = span.text(self.source);
        let equals = text.find('=').unwrap_or(text.len());
        let start = span.start as usize;
        let name = Span::new(start, start + equals).trimmed(self.source);
        if !is_identifier(name.text(self.source)) {
            return;
        }
        let value = text.get(equals + 1..).unwrap_or_default().trim().trim_start_matches('$');
        self.declare(name);
        self.code.push(match value {
            "index" | "count" => " = 0 as number;\n",
            "first" | "last" | "even" | "odd" => " = false as boolean;\n",
            _ => " = {} as any;\n",
        });
    }

    /// The head of a loop over `item of list`.
    fn each(&mut self, head: Option<Span>, separator: &str) {
        let parts = head.and_then(|head| {
            let found = head.text(self.source).find(separator)?;
            let start = head.start as usize;
            let item = Span::new(start, start + found).trimmed(self.source);
            is_identifier(item.text(self.source))
                .then(|| (item, Span::new(start + found + separator.len(), head.end as usize)))
        });
        if let Some((item, list)) = parts {
            self.code.push("for (const ");
            self.code.copy(self.source, item, Feature::All);
            self.declared.push(item.text(self.source));
            self.code.push(" of __VLS_each");
            self.expression(list);
            self.code.push(") ");
        } else if let Some(head) = head {
            self.statement(head);
        }
    }

    /// Opens the block of `*ngIf="..."`, `*ngFor="..."` and the like.
    fn structural(&mut self, name: Span, value: Option<Span>) {
        let source = self.source;
        // Here a comma separates like a semicolon, and ends a pipe.
        let parts: Vec<Span> = self
            .statements_of(value)
            .into_iter()
            .flat_map(|part| {
                if has_pipe(part.text(source)) {
                    split_top_level(source, part, b',')
                } else {
                    vec![part]
                }
            })
            .collect();
        let first = parts.first().copied();
        match name.text(source) {
            "*ngIf" => {
                let Some(first) = first else {
                    self.code.push("{\n");
                    return;
                };
                // `*ngIf="value as name"`
                let text = first.text(source);
                let (condition, alias) = match text.rfind(" as ") {
                    Some(found) => {
                        let start = first.start as usize;
                        let alias = Span::new(start + found + 4, first.end as usize);
                        (Span::new(start, start + found), Some(alias.trimmed(source)))
                    }
                    None => (first, None),
                };
                self.condition(condition);
                self.code.push("{\n");
                if let Some(text) = self.repeated(condition) {
                    self.guards.push((format!("if (!({text}\n)) return;\n"), self.declared.len()));
                }
                if let Some(alias) = alias {
                    self.alias(alias, condition);
                }
            }
            "*ngFor" => {
                let head = first.map(|first| {
                    let first = first.trimmed(source);
                    let skipped = if first.text(source).starts_with("let ") { 4 } else { 0 };
                    Span { start: first.start + skipped, end: first.end }
                });
                self.each(head, " of ");
                self.code.push("{\n");
            }
            _ => {
                self.code.push("{\n");
                // `*directive="expression; let name"`
                if let Some(first) = first.filter(|first| {
                    let text = first.text(source).trim_start();
                    !text.is_empty() && !text.starts_with("let ")
                }) {
                    self.statement(first);
                }
            }
        }
        for (i, part) in parts.iter().enumerate() {
            let part = part.trimmed(source);
            let text = part.text(source);
            if let Some(rest) = text.strip_prefix("let ") {
                if i > 0 || name.text(source) != "*ngFor" {
                    let start = part.end as usize - rest.len();
                    self.declaration(Span::new(start, part.end as usize));
                }
            } else if i > 0 {
                // `trackBy: function`, `else template`, `index as i`
                if let Some((value, alias)) = text.split_once(" as ") {
                    let start = part.end as usize - alias.len();
                    let alias = Span::new(start, part.end as usize).trimmed(source);
                    if is_identifier(alias.text(source)) {
                        self.declare(alias);
                        self.code.push(match value.trim() {
                            "index" | "count" => " = 0 as number;\n",
                            _ => " = false as boolean;\n",
                        });
                    }
                } else if let Some(length) = text.find([':', ' ']) {
                    self.statement(Span::new(part.start as usize + length + 1, part.end as usize));
                }
            }
        }
    }

    fn element(&mut self, element: &Element) {
        let source = self.source;
        let tag = element.tag.text(source);
        let depth = self.guards.len();
        let declared = self.declared.len();
        let structural =
            element.attributes.iter().find(|(name, _)| name.text(source).starts_with('*'));
        match structural {
            Some(&(name, value)) => self.structural(name, value),
            None => self.code.push("{\n"),
        }
        let is_view = structural.is_some() || tag == "ng-template";
        if structural.is_some() {
            self.references(&element.children);
        }
        // Names of the element itself, in its own view.
        for &(name, value) in &element.attributes {
            let text = name.text(source);
            if tag == "ng-template" && text.starts_with("let-") {
                let variable = Span { start: name.start + 4, end: name.end };
                if is_identifier(variable.text(source)) {
                    self.declare(variable);
                    self.code.push(" = {} as any;\n");
                }
            } else if text.starts_with('#')
                && structural.is_some()
                && tag != "ng-template"
                && is_identifier(&text[1..])
            {
                self.declare(Span { start: name.start + 1, end: name.end });
                let is_element = value.is_none() && !tag.contains('-');
                self.code.push(&if is_element {
                    format!(" = __VLS_dom({});\n", quoted(tag))
                } else {
                    " = {} as any;\n".to_string()
                });
            }
        }
        if tag.contains('-') {
            self.code.push(&format!("({{}} as {}).", lookup("Component", tag)));
            self.code.mapped("tag", element.tag, Kind::ATOM, LINK);
            self.code.push(";\n");
        }
        self.hosts(element);
        for &(name, value) in &element.attributes {
            if let Some(value) = value {
                self.attribute(element, name, value);
            }
        }
        if is_view && structural.is_none() {
            self.view(&element.children);
        } else {
            self.nodes(&element.children);
        }
        self.code.push("}\n");
        self.guards.truncate(depth);
        self.declared.truncate(declared);
    }

    /// Refers to the member of a component or directive that an attribute in brackets names.
    fn member(&mut self, interface: &str, attribute: Span, brackets: u32) {
        let name = Span { start: attribute.start + brackets, end: attribute.end - brackets };
        if name.start < name.end && is_identifier(name.text(self.source)) {
            self.code.push(&format!("({{}} as __VLS_Members<{interface}>)."));
            self.code.copy(self.source, name, LINK);
            self.code.push(";\n");
        }
    }

    /// Declares the interfaces of everything that can be on the element, once for all of its bindings. The names of the
    /// bindings select, too.
    fn hosts(&mut self, element: &Element) {
        let names = || element.attributes.iter().map(|(name, _)| name.text(self.source));
        if !names().any(|name| name.starts_with(['[', '(']) || name.starts_with("on-")) {
            return;
        }
        let tag = element.tag.text(self.source);
        let component = if tag.contains('-') {
            quoted(&interface("Component", tag))
        } else {
            "never".to_string()
        };
        let mut directives = String::new();
        for name in names().map(|name| name.trim_matches(['[', ']', '(', ')'])) {
            if is_name(name) {
                directives.push_str(&quoted(&interface("Directive", name)));
                directives.push_str(" | ");
            }
        }
        self.code.push(&format!(
            "type __VLS_Component = {component};\ntype __VLS_Directives = {directives}never;\n"
        ));
    }

    /// `[name]="value"`, `[(name)]="value"`
    fn input(&mut self, element: &Element, name: Span, value: Span) {
        let text = name.text(self.source);
        let (inner, brackets, check) = if let Some(inner) =
            text.strip_prefix("[(").and_then(|text| text.strip_suffix(")]"))
        {
            (inner, 2, "__VLS_TwoWay")
        } else if let Some(inner) = text.strip_prefix('[').and_then(|text| text.strip_suffix(']')) {
            (inner, 1, "__VLS_Input")
        } else {
            ("", 0, "")
        };
        if !is_identifier(inner) || value.text(self.source).trim().is_empty() {
            self.statement(value);
            return;
        }
        let tag = element.tag.text(self.source);
        let interface =
            if tag.contains('-') { lookup("Component", tag) } else { lookup("Directive", inner) };
        self.member(&interface, name, brackets);
        self.code.push(&format!(
            "__VLS_accept<{check}<__VLS_Component, __VLS_Directives, {}>>",
            quoted(inner)
        ));
        self.statement(value);
    }

    /// `size="large"` on a component is the input `size`, if it has one.
    fn static_input(&mut self, element: &Element, name: Span, value: Span) {
        let source = self.source;
        let (tag, text) = (element.tag.text(source), name.text(source));
        let is_attribute = matches!(text, "class" | "id" | "style" | "slot" | "ngProjectAs");
        let is_plain = !value.text(source).contains(['{', '&', '\n', '\r']);
        if tag.contains('-') && !is_attribute && is_plain && is_identifier(text) {
            self.member(&lookup("Component", tag), name, 0);
            let component = quoted(&interface("Component", tag));
            self.code
                .push(&format!("__VLS_accept<__VLS_Input<{component}, never, {}>>(", quoted(text)));
            self.code.string(value.text(source), value);
            self.code.push(");\n");
        }
    }

    fn attribute(&mut self, element: &Element, name: Span, value: Span) {
        let source = self.source;
        let text = name.text(source);
        if text.starts_with(['*', '#']) {
            return;
        }
        let event = text
            .strip_prefix('(')
            .and_then(|event| event.strip_suffix(')'))
            .or_else(|| text.strip_prefix("on-"));
        if let Some(event) = event {
            // `keyup.enter` is a `keyup` event, but not an output `keyup`. Other elements can have outputs with the
            // names of events.
            let output = quoted(event);
            let event = event.split('.').next().unwrap_or_default();
            let event = quoted(event.split(':').next_back().unwrap_or_default());
            let kind = if element.tag.text(source).contains('-') {
                // `(name)` or `on-name`
                let (before, after) = if text.starts_with('(') { (1, 1) } else { ("on-".len(), 0) };
                let name = Span::new(name.start as usize + before, name.end as usize - after);
                self.member(&lookup("Component", element.tag.text(source)), name, 0);
                format!("__VLS_Output<__VLS_Component, __VLS_Directives, {output}, any>")
            } else {
                format!(
                    "__VLS_Output<__VLS_Component, __VLS_Directives, {output}, __VLS_Event<{event}>>"
                )
            };
            self.code.push(&format!("(($event: {kind}) => {{\n"));
            for (guard, at) in self.guards.clone() {
                if is_hidden(&guard, &self.declared[at..]) {
                    continue;
                }
                let start = self.code.len();
                self.code.push(&guard);
                self.expressions.push((start, self.code.len()));
            }
            self.content_with(value, false);
            self.code.push("});\n");
        } else if text.starts_with('[') || text.starts_with("bind-") {
            // An animation can be named without a state.
            if !value.text(source).trim().is_empty() || !text.starts_with("[@") {
                self.input(element, name, value);
            }
        } else {
            self.static_input(element, name, value);
            // `title="{{ name }}"`
            let mut pos = value.start as usize;
            while let Some(found) = source[pos..value.end as usize].find("{{") {
                let start = pos + found + 2;
                let end = source[start..value.end as usize]
                    .find("}}")
                    .map_or(value.end as usize, |n| start + n);
                self.statement(Span::new(start, end));
                pos = end;
            }
        }
    }
}

/// What the names of elements, inputs and outputs are good for. They complete as HTML.
const LINK: Feature = Feature::All.difference(Feature::Completion);

/// Words that are names in a template but not in TypeScript.
const KEYWORDS: [&str; 27] = [
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do",
    "enum", "export", "extends", "finally", "for", "function", "import", "new", "return", "super",
    "switch", "throw", "try", "while", "with", "yield", "await",
];

/// Where members of the component with such names start, as in `delete.emit()`.
fn keyword_names(text: &str) -> Vec<usize> {
    let mut result = Vec::new();
    let mut pos = 0;
    while let Some(first) = text[pos..].chars().next() {
        if matches!(first, '"' | '\'' | '`') {
            let length = text[pos + 1..].find(first).map_or(text.len() - pos, |n| n + 2);
            pos += length;
            continue;
        }
        if !is_word(first) {
            pos += first.len_utf8();
            continue;
        }
        let length = text[pos..].find(|c| !is_word(c)).unwrap_or(text.len() - pos);
        // A member of something else, or a key.
        let before = text[..pos].trim_end();
        let is_key =
            before.ends_with(['{', ',']) && text[pos + length..].trim_start().starts_with(':');
        if !is_key && !before.ends_with('.') && KEYWORDS.contains(&&text[pos..pos + length]) {
            result.push(pos);
        }
        pos += length;
    }
    result
}

fn escaped(text: &str) -> std::borrow::Cow<'_, str> {
    let names = keyword_names(text);
    if names.is_empty() {
        return text.into();
    }
    let mut result = String::with_capacity(text.len() + names.len() * 5);
    let mut from = 0;
    for name in names {
        result.push_str(&text[from..name]);
        result.push_str("this.");
        from = name;
    }
    result.push_str(&text[from..]);
    result.into()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// Whether there can be a pipe in the text: a `|` that is not a part of `||`.
fn has_pipe(text: &str) -> bool {
    let bytes = text.as_bytes();
    memchr::memchr_iter(b'|', bytes)
        .any(|i| bytes.get(i + 1) != Some(&b'|') && (i == 0 || bytes[i - 1] != b'|'))
}

/// Whether one of the names declared since a condition with pipes is in it. Repeated, it would be about that.
fn is_hidden(condition: &str, declared: &[&str]) -> bool {
    !declared.is_empty()
        && condition.contains("__VLS_")
        && condition.split(|c| !is_word(c)).any(|word| declared.contains(&word))
}

/// An expression, with the pipes in it from left to right. A pipe before another one is in the value of that.
struct Expression {
    span: Span,
    pipes: Vec<Pipe>,
}

/// `value | name: argument`
struct Pipe {
    span: Span,
    value: Expression,
    name: Span,
    arguments: Vec<Expression>,
}

/// The pipe before a generic one: if it is not known here, neither is what the generic one returns.
fn pipe_before<'a>(source: &'a str, mut pipe: &Pipe) -> Option<&'a str> {
    while GENERIC_PIPES.contains(&pipe.name.text(source)) {
        let whole = pipe.value.span.trimmed(source);
        pipe = pipe.value.pipes.last()?;
        if pipe.span.trimmed(source) != whole {
            return None;
        }
        let name = pipe.name.text(source);
        if is_identifier(name) && !PIPES.iter().any(|(pipe, _)| *pipe == name) {
            return Some(name);
        }
    }
    None
}

/// Whether an expression of a template is `value | name`, and not only has that in it.
pub fn is_pipe(expression: &str) -> bool {
    let whole = Span::new(0, expression.len());
    let pipes = pipes_of(expression, whole).pipes;
    pipes.last().is_some_and(|pipe| pipe.span.trimmed(expression) == whole.trimmed(expression))
}

/// Finds the pipes of an expression.
fn pipes_of(source: &str, span: Span) -> Expression {
    let mut pipes = Vec::new();
    if has_pipe(span.text(source)) {
        let mut scanner = Pipes {
            bytes: &source.as_bytes()[..span.end as usize],
            source,
            pos: span.start as usize,
            depth: 0,
        };
        scanner.list(&mut pipes);
    }
    Expression { span, pipes }
}

/// Reads expressions like Angular's parser, but only as far as it matters for where pipes start and end.
struct Pipes<'a> {
    /// The source up to the end of the expression.
    bytes: &'a [u8],
    source: &'a str,
    pos: usize,
    depth: usize,
}

impl Pipes<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    /// What is in brackets, up to the closing one.
    fn list(&mut self, pipes: &mut Vec<Pipe>) {
        loop {
            self.piped(pipes);
            if matches!(self.peek(), None | Some(b')' | b']' | b'}')) {
                return;
            }
            // A separator, or the colon after a key.
            self.pos += 1;
        }
    }

    /// An expression and the pipes after it.
    fn piped(&mut self, pipes: &mut Vec<Pipe>) {
        if self.depth == MAX_DEPTH {
            self.pos = self.bytes.len();
            return;
        }
        self.depth += 1;
        // `...a | b` spreads what the pipe returns.
        let rest = &self.bytes[self.pos..];
        let space = rest.len() - rest.trim_ascii_start().len();
        if rest[space..].starts_with(b"...") {
            self.pos += space + 3;
        }
        let start = self.pos;
        let mut value = self.operand();
        while self.peek() == Some(b'|') {
            let bar = self.pos;
            self.pos = self.bytes[bar + 1..]
                .iter()
                .position(|byte| matches!(byte, b'|' | b':' | b',' | b';' | b')' | b']' | b'}'))
                .map_or(self.bytes.len(), |length| bar + 1 + length);
            let name = Span::new(bar + 1, self.pos).trimmed(self.source);
            // `a | b ?? c` is a mistake that stays one. A word is the next part of a structural directive.
            let after = name.text(self.source).trim_start_matches(is_word).trim_start();
            if after.starts_with(|c| !is_word(c) && c != '/') {
                self.pos = bar + 1;
                let rest = self.operand();
                value.span.end = rest.span.end;
                value.pipes.extend(rest.pipes);
                continue;
            }
            let mut arguments = Vec::new();
            while self.peek() == Some(b':') {
                self.pos += 1;
                arguments.push(self.operand());
            }
            let span = Span::new(start, self.pos);
            value = Expression { span, pipes: vec![Pipe { span, value, name, arguments }] };
        }
        pipes.append(&mut value.pipes);
        self.depth -= 1;
    }

    /// An expression up to a pipe, a separator or a closing bracket.
    fn operand(&mut self) -> Expression {
        let start = self.pos;
        let mut pipes = Vec::new();
        while let Some(byte) = self.peek() {
            let next = self.bytes.get(self.pos + 1);
            match byte {
                b'"' | b'\'' | b'`' => self.string(byte, &mut pipes),
                b'/' if next == Some(&b'/') => {
                    self.pos = memchr::memchr(b'\n', &self.bytes[self.pos..])
                        .map_or(self.bytes.len(), |length| self.pos + length);
                }
                b'(' | b'[' | b'{' => {
                    self.pos += 1;
                    self.list(&mut pipes);
                    self.pos += 1;
                }
                b'|' if next == Some(&b'|') => self.pos += 2,
                b'?' if matches!(next, Some(b'?' | b'.')) => self.pos += 2,
                // Each side of a condition has its own pipes: `a ? b : c | d` is `a ? b : (c | d)`.
                b'?' => {
                    self.pos += 1;
                    self.piped(&mut pipes);
                    if self.peek() == Some(b':') {
                        self.pos += 1;
                        self.piped(&mut pipes);
                    }
                    break;
                }
                b'|' | b':' | b',' | b';' | b')' | b']' | b'}' => break,
                _ => self.pos += 1,
            }
        }
        self.pos = self.pos.min(self.bytes.len());
        Expression { span: Span::new(start, self.pos), pipes }
    }

    /// A string, with the pipes in the substitutions of a template.
    fn string(&mut self, quote: u8, pipes: &mut Vec<Pipe>) {
        self.pos += 1;
        while let Some(byte) = self.peek() {
            self.pos += 1;
            match byte {
                b'\\' => self.pos += 1,
                b'$' if quote == b'`' && self.peek() == Some(b'{') => {
                    self.pos += 1;
                    self.list(pipes);
                    self.pos += 1;
                }
                _ if byte == quote => return,
                _ => {}
            }
        }
    }
}

/// The parts of `span` between separators outside of brackets and strings.
fn split_top_level(source: &str, span: Span, separator: u8) -> Vec<Span> {
    let bytes = source.as_bytes();
    let (start, end) = (span.start as usize, span.end as usize);
    let mut parts = Vec::new();
    let mut part = start;
    let mut depth = 0_i32;
    let mut pos = start;
    while pos < end {
        let byte = bytes[pos];
        match byte {
            b'"' | b'\'' | b'`' => {
                let mut scanner = Pipes { bytes: &bytes[..end], source, pos, depth: 0 };
                scanner.string(byte, &mut Vec::new());
                let last = scanner.pos.min(end) - 1;
                if last > pos && bytes[last] == byte {
                    pos = last;
                }
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ if byte == separator && depth == 0 => {
                parts.push(Span::new(part, pos));
                part = pos + 1;
            }
            _ => {}
        }
        pos += 1;
    }
    parts.push(Span::new(part, end));
    parts
}
