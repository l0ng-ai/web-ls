//! Angular templates, in files of their own or in the component's decorator.
//!
//! The generated module has a class that extends the component's, so that the template's expressions can be written as
//! uses of `this`, those of protected members included. The component of a template in a file of its own is the one that
//! names it in `templateUrl` (`angular_types`). If that is not a plain string, the names of Angular's style guide decide:
//! `user-list.html` belongs to `UserList` in `user-list.ts`, `user-list.component.html` to `UserListComponent` in
//! `user-list.component.ts`. Otherwise every expression has the type `any`.

mod pipe_bar;

use std::fmt::Write as _;
use std::ops::Range;

use tsrs_ast::{Kind as SyntaxKind, Node as SyntaxNode, SourceFile};
use tsrs_core::{P, ScriptKind, tspath};
use tsrs_scanner::get_token_pos_of_node;
use tsrs_spanmap::{Feature, Kind};

use crate::angular_types::{self, HTML_ATTRIBUTES, interface, is_name, lookup};
use crate::code::{Code, Edit, Piece, Span};
use crate::expression::{camelize, capitalize, closers_with, is_identifier, quoted};
use crate::scope::free_names;
use crate::{Output, with_syntax_tree};
pub use pipe_bar::is_before_pipe_name;
use web_syntax::script::angular_pattern_end;

/// What is between these is there twice, and has its problems in the other place.
pub const UNCHECKED: (&str, &str) = ("let __VLS_value = ", ";// __VLS_value\n");

/// Parameters for which the source has a value are patterns: an inlay hint would show the name of another one.
const HELPERS: &str = "\
type __VLS_Any<T> = 0 extends 1 & T ? true : false;
declare function $any(value: any): any;
declare function $safeNavigationMigration<T>(value: T): T;
declare function __VLS_truthy<T>({}: T): Exclude<T, false | 0 | \"\" | null | undefined>;
type __VLS_Event<K extends string> = K extends keyof HTMLElementEventMap ? HTMLElementEventMap[K] : any;
declare function __VLS_dom<K extends string>(tag: K): K extends keyof HTMLElementTagNameMap ? HTMLElementTagNameMap[K] : any;
declare function __VLS_each<T>({}: T): __VLS_Any<T> extends true ? any[] : NonNullable<T> extends Iterable<infer U> ? U[] : any[];
declare function __VLS_target<K extends keyof HTMLElementTagNameMap>(target: unknown): asserts target is typeof import(\"@angular/core\") extends { ɵassertType: any } ? HTMLElementTagNameMap[K] : unknown;
type __VLS_ClassOf<C> = C extends abstract new (...args: any) => infer I ? abstract new () => I : C;
type __VLS_Common = typeof import(\"@angular/common\");
type __VLS_Pipe<K extends string> = __VLS_Common extends { [P in K]: new (...args: any) => { transform: infer F } } ? F : any;
declare function __VLS_pipe_after<T>(): <R>({}: R) => __VLS_Any<T> extends true ? any : R;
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

/// Attributes of HTML besides `HTML_ATTRIBUTES` that say nothing about a directive if they have no brackets.
const MORE_ATTRIBUTES: [&str; 23] = [
    "accept",
    "background",
    "border",
    "color",
    "cols",
    "controls",
    "default",
    "kind",
    "loading",
    "loop",
    "media",
    "method",
    "muted",
    "rel",
    "rows",
    "scope",
    "span",
    "start",
    "step",
    "summary",
    "target",
    "width",
    "wrap",
];

/// Nesting beyond this is read as if it were flat.
const MAX_DEPTH: usize = 200;

pub fn generate(file_name: &str, source: &str) -> Output {
    let base = &*tspath::get_base_file_name(file_name);
    let module = base.strip_suffix(".html").unwrap_or(base);
    let class = capitalize(&camelize(&module.replace('.', "-")));
    translate(
        file_name,
        source,
        0,
        module,
        &[&class, &format!("{class}Component"), "default"],
        Some(file_name),
    )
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
    inline_templates(file)
        .into_iter()
        .map(|(class, template)| {
            translate(
                file.file_name(),
                &source[..template.end],
                template.start,
                module,
                &[class],
                None,
            )
        })
        .collect()
}

/// The names of the classes with a template string that is translated, and where its text is.
pub fn inline_templates(file: P<SourceFile>) -> Vec<(&'static str, Range<usize>)> {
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
            if let Some(span) = plain_text(file, template) {
                // `export default class` has no other name for other modules.
                let class = if is_default { "default" } else { name.text() };
                result.push((class, span.start as usize..span.end as usize));
            }
        }
    }
    result
}

/// The text of a string. None with escapes, where it is not the source's, or for one that is still being written.
fn plain_text(file: P<SourceFile>, string: P<SyntaxNode>) -> Option<Span> {
    let source = file.text();
    let end = string.end().source_offset().unwrap_or_default() as usize - 1;
    let start = get_token_pos_of_node(string, file, false) as usize + 1;
    // Without its quote, the last byte is a part of the text.
    let text = source.get(start..end)?;
    let is_plain = !text.contains('\\') && source.as_bytes()[start - 1] == source.as_bytes()[end];
    is_plain.then(|| Span::new(start, end))
}

/// The expressions in templates that use the variables of structural directives, each with the variable.
///
/// Angular knows the types of those with `strictTemplates` only. The file is a template or a module.
pub fn uses_of_context(file: P<SourceFile>, source: &str) -> Vec<(Span, Span)> {
    let extension = std::path::Path::new(file.file_name()).extension();
    let templates = if extension.is_some_and(|extension| extension == "html") {
        vec![Span::new(0, source.len())]
    } else {
        let classes = file.statements().nodes().iter();
        classes
            .filter(|class| class.kind() == SyntaxKind::ClassDeclaration)
            .flat_map(|class| class.modifier_nodes())
            .filter_map(|&node| plain_text(file, template_of(node)?))
            .collect()
    };
    let uses = templates.into_iter().flat_map(|span| {
        let source = &source[..span.end as usize];
        let nodes = Parser { source, pos: span.start as usize, open: Vec::new() }.parse();
        let mut writer = Writer::new(source);
        writer.view(&nodes);
        writer.context_uses
    });
    uses.collect()
}

/// Whether a problem at `range` is about one of the variables: in the range, or in what the range is a member of.
///
/// The types of an argument and of what is assigned to are also about the called function and the assigned value.
pub fn is_of_context(uses: &[(Span, Span)], source: &str, range: Span, is_value: bool) -> bool {
    let (from, to) = (range.start as usize, range.end as usize);
    uses.iter().any(|(span, name)| {
        let (start, end) = (span.start as usize, span.end as usize);
        let is_in = |from: usize, to: usize| {
            let (from, to) = (from.max(start), to.min(end));
            from < to && mentions(&source[from..to], name.text(source))
        };
        if from < start || from > end {
            return false;
        }
        let rest = &source[to.min(end)..end];
        let after = rest.trim_start();
        // `a = b`, `a += b`
        let equals = after.trim_start_matches(['+', '-', '*', '/', '%', '&', '|', '^', '?']);
        let is_assigned = equals.starts_with('=') && !equals.starts_with("==");
        let call = call_of(source.as_bytes(), start, from).filter(|_| !after.starts_with('('));
        is_in(start_of(source.as_bytes(), start, from), to)
            || is_value
                && (call.is_some_and(|at| is_in(start_of(source.as_bytes(), start, at), at))
                    || is_assigned && is_in(to, to + rest.find(';').unwrap_or(rest.len())))
    })
}

/// Where the members and calls start that the one at `pos` ends: at `a` in `a.b(c).d`.
fn start_of(bytes: &[u8], start: usize, mut pos: usize) -> usize {
    let mut depth = 0_u32;
    while pos > start {
        match bytes[pos - 1] {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth > 0 => depth -= 1,
            b'.' | b'?' | b'!' | b'_' | b'$' => {}
            byte if depth > 0 || byte.is_ascii_alphanumeric() || !byte.is_ascii() => {}
            _ => break,
        }
        pos -= 1;
    }
    pos
}

/// Where the arguments start that have one at `pos`.
fn call_of(bytes: &[u8], start: usize, pos: usize) -> Option<usize> {
    let mut depth = 0_u32;
    let mut at = pos;
    while at > start {
        at -= 1;
        match bytes[at] {
            quote @ (b'"' | b'\'' | b'`') => {
                at = memchr::memrchr(quote, &bytes[start..at])? + start;
            }
            b')' | b']' | b'}' => depth += 1,
            b'(' if depth == 0 => return Some(at),
            b'[' | b'{' | b';' if depth == 0 => return None,
            b'(' | b'[' | b'{' => depth -= 1,
            _ => {}
        }
    }
    None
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

/// Translates the template from `start` to the end of `source`. The component is the one that names the file
/// `template`, or else the first of `classes` that the module exports.
fn translate(
    file_name: &str,
    source: &str,
    start: usize,
    module: &str,
    classes: &[&str],
    template: Option<&str>,
) -> Output {
    let nodes = Parser { source, pos: start, open: Vec::new() }.parse();
    let mut writer = Writer::new(source);
    writer.code.push(HELPERS);
    writer.code.push(angular_types::HELPERS);
    for (name, pipe) in PIPES {
        let _ =
            writeln!(writer.code.text, "declare const __VLS_pipe_{name}: __VLS_Pipe<\"{pipe}\">;");
    }
    let helpers = writer.code.text.len();
    let mut class = String::new();
    if let Some(template) = template {
        let interface = angular_types::template_interface(template);
        let _ = writeln!(writer.code.text, "declare global {{ interface {interface} {{}} }}");
        for owner in ["own", "other"] {
            let _ =
                write!(class, "{interface} extends {{ {owner}: infer C }} ? __VLS_ClassOf<C> : ");
        }
    }
    class.push_str("string extends keyof __VLS_Module ? any : ");
    for name in classes {
        let _ = write!(
            class,
            "__VLS_Module extends {{ {}: infer C }} ? __VLS_ClassOf<C> : ",
            quoted(name)
        );
    }
    class.push_str("any");
    let _ = write!(
        writer.code.text,
        "type __VLS_Module = typeof import({});\n\
         declare const __VLS_Class: {class};\n\
         abstract class Template extends __VLS_Class {{\n__VLS_template() {{\n",
        // NodeNext ESM requires the runtime extension even in a type query.
        quoted(&format!("./{module}.js"))
    );
    writer.view(&nodes);
    let shared = writer.shared.concat();
    writer.code.push(&format!("}}\n}}\n{shared}export {{}};\n"));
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
                || matches!(name, "undefined" | "$any" | "$event" | "$safeNavigationMigration")
                || name.starts_with("__VLS_")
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
                        features: features & Feature::InlayHints,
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
        let Some(name) = block_name(rest) else {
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
                let is_closing = rest[..length].ends_with('/') && rest[length..].starts_with('>');
                let length = length - usize::from(is_closing);
                let start = self.pos;
                self.pos += length;
                Span::new(start, self.pos)
            };
            result.push((name, Some(value)));
        }
    }
}

/// The name of the block that the text after `@` starts.
fn block_name(text: &str) -> Option<&'static str> {
    // Longer names first: `else if` starts with `else`.
    BLOCKS.iter().copied().find(|name| {
        text.strip_prefix(name).is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()))
    })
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
    /// Variables around the position whose types come from the context of a structural directive.
    context_names: Vec<Span>,
    /// The expressions with them, once for each.
    context_uses: Vec<(Span, Span)>,
    /// Variables around the position with names that TypeScript does not allow. They get a prefix.
    reserved: Vec<Span>,
    /// Declarations for after the class.
    shared: Vec<String>,
}

impl<'a> Writer<'a> {
    fn new(source: &'a str) -> Self {
        Writer {
            source,
            code: Code::default(),
            expressions: Vec::new(),
            guards: Vec::new(),
            declared: Vec::new(),
            context_names: Vec::new(),
            context_uses: Vec::new(),
            reserved: Vec::new(),
            shared: Vec::new(),
        }
    }

    /// Writes `const name`.
    fn declare(&mut self, name: Span) {
        self.code.push("const ");
        let text = name.text(self.source);
        if KEYWORDS.contains(&text) || STRICT_KEYWORDS.contains(&text) {
            self.code.mapped(&format!("__VLS_{text}"), name, Kind::ALIAS, Feature::All);
            self.reserved.push(name);
        } else if OPERATORS.contains(&text) {
            self.code.mapped(&format!("__VLS_{text}"), name, Kind::ALIAS, Feature::All);
        } else {
            self.code.copy(self.source, name, Feature::All);
        }
        self.type_hint(name);
        self.declared.push(text);
    }

    /// After a name without a type: where the hint with the type is.
    fn type_hint(&mut self, name: Span) {
        self.code.mapped(
            " ",
            Span { start: name.end, end: name.end },
            Kind::ATOM,
            Feature::InlayHints,
        );
    }

    /// Where names in an expression need a prefix, and which: variables, or members of the component.
    fn prefixes(&self, text: &str) -> Vec<(usize, &'static str)> {
        let is_variable =
            |word: &str| self.reserved.iter().any(|name| name.text(self.source) == word);
        let names = keyword_names(text, |word| KEYWORDS.contains(&word) || is_variable(word));
        let names = names
            .into_iter()
            .map(|(at, word)| (at, if is_variable(word) { "__VLS_" } else { "this." }));
        names.collect()
    }

    /// Notes that the type of a variable comes from that of a value.
    fn derive(&mut self, name: Span, value: Span) {
        if self
            .context_uses
            .iter()
            .any(|(used, _)| used.start < value.end && value.start < used.end)
        {
            self.context_names.push(name);
        }
    }

    fn copy(&mut self, span: Span) {
        let start = self.code.len();
        let mut from = span.start as usize;
        for (name, prefix) in self.prefixes(span.text(self.source)) {
            let at = span.start as usize + name;
            self.code.copy(self.source, Span::new(from, at), Feature::All);
            from = at;
            if prefix == "this." {
                // A problem with the whole name starts here.
                self.code.mapped(prefix, Span::new(at, at), Kind::ATOM, Feature::InlayHints);
            } else {
                from += self.source[at..].find(|c| !is_word(c)).unwrap_or(self.source.len() - at);
                let name = Span::new(at, from);
                let text = format!("{prefix}{}", name.text(self.source));
                self.code.mapped(&text, name, Kind::ALIAS, Feature::All);
            }
        }
        self.code.copy(self.source, Span::new(from, span.end as usize), Feature::All);
        self.expressions.push((start, self.code.len()));
    }

    /// Writes `(expression)`. One that would break the code around it is left out.
    fn expression(&mut self, span: Span) {
        self.code.push("(");
        self.content(span);
        self.end(span, ")");
    }

    /// Closes what an expression is in. One that ends too early has its problem here.
    fn end(&mut self, expression: Span, closing: &str) {
        let end = Span { start: expression.end, end: expression.end };
        self.code.mapped(closing, end, Kind::ATOM, Feature::None);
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
        for &name in &self.context_names {
            if mentions(text, name.text(self.source)) {
                self.context_uses.push((span, name));
            }
        }
        match closers_with(text, angular_pattern_end) {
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
            // In parentheses it gets no hint with the name of a parameter: it is not where arguments are.
            let value = pipe.value.span.trimmed(self.source);
            self.code.push("(");
            // Around no value they would be a problem of their own.
            let has_value = value.start < value.end;
            if has_value {
                let start = Span { end: value.start, ..value };
                self.code.mapped("(", start, Kind::ATOM, Feature::None);
            }
            self.piped(&pipe.value);
            if has_value {
                let end = Span { start: value.end, ..value };
                self.code.mapped(")", end, Kind::ATOM, Feature::None);
            }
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
        // A mistake would be shown again, where no source is: `user.` still needs a name.
        if text.trim().is_empty()
            || is_unfinished(text)
            || !closers_with(text, angular_pattern_end)?.is_empty()
        {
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

    /// Writes the contents of a view: an element's `#name` can be used anywhere in it.
    fn view(&mut self, nodes: &[Node]) {
        self.references(nodes, &mut Vec::new());
        self.nodes(nodes);
    }

    /// Declares the names of elements in a view, but for those in `seen`: the first one with a name has it.
    fn references(&mut self, nodes: &[Node], seen: &mut Vec<&'a str>) {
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
            let mut names = Vec::new();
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
                // Twice in one element is a mistake.
                let is_twice = names.contains(&&text[1..]);
                names.push(&text[1..]);
                if seen.contains(&&text[1..]) && !is_twice {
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
            seen.extend(names);
            if !is_own_view {
                self.references(&element.children, seen);
            }
        }
    }

    fn nodes(&mut self, nodes: &[Node]) {
        // The conditions before an `@else`.
        let mut chain: Vec<String> = Vec::new();
        // Those that it is in, for the values with a name.
        let mut blocks = 0;
        for node in nodes {
            if !matches!(node, Node::Block { name: "else" | "else if", .. }) {
                self.code.push(&"}\n".repeat(std::mem::take(&mut blocks)));
            }
            match node {
                Node::Interpolation(span) => self.statement(*span),
                Node::Element(element) => self.element(element),
                Node::Block { name, parameters, children } => {
                    let scope = (self.context_names.len(), self.reserved.len());
                    self.block(name, *parameters, children, &mut chain, &mut blocks);
                    if *name != "let" {
                        self.context_names.truncate(scope.0);
                        self.reserved.truncate(scope.1);
                    }
                }
            }
        }
        self.code.push(&"}\n".repeat(blocks));
    }

    fn block(
        &mut self,
        name: &str,
        parameters: Option<Span>,
        children: &[Node],
        chain: &mut Vec<String>,
        blocks: &mut usize,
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
                        let value = Span::new(start + equals + 1, span.end as usize);
                        self.statement(value);
                        self.derive(variable, value);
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
                // `@if (value; as name)`
                let aliases: Vec<Span> = parts
                    .iter()
                    .flatten()
                    .skip(1)
                    .filter_map(|part| {
                        let part = part.trimmed(self.source);
                        let alias = part.text(self.source).strip_prefix("as ")?.trim_start();
                        Some(Span::new(part.end as usize - alias.len(), part.end as usize))
                    })
                    .collect();
                if let Some(condition) = condition.filter(|_| name != "else") {
                    let text = self.repeated(condition);
                    if aliases.is_empty() {
                        self.code.push("if (");
                        self.expression(condition);
                        self.code.push(") ");
                    } else {
                        // An `@else` after it is in this block, too.
                        *blocks += 1;
                        self.value(condition, text.is_some());
                    }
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
                if let Some(condition) = condition.filter(|_| !aliases.is_empty()) {
                    self.code.push("if (__VLS_value) {\n");
                    self.aliases(&aliases, condition, "__VLS_value");
                }
                self.view(children);
                self.code.push(if aliases.is_empty() { "}\n" } else { "}\n}\n" });
                self.guards.truncate(depth);
                if name == "else" {
                    chain.clear();
                }
            }
            "for" => {
                let parts = self.statements_of(parameters);
                let head = parts.first().copied();
                self.each(head);
                for name in ["$index", "$count"] {
                    self.code.push(&format!("const {name} = 0 as number;\n"));
                    self.declared.push(name);
                }
                for name in ["$first", "$last", "$even", "$odd"] {
                    self.code.push(&format!("const {name} = false as boolean;\n"));
                    self.declared.push(name);
                }
                // With the space at the end: after `track ` completion asks for what is still to be written.
                let parts = || {
                    let rest = parts.iter().skip(1);
                    rest.map(|part| Span { start: part.trimmed(self.source).start, ..*part })
                };
                // `track` can use a name for `$index`, also one that is after it.
                let is_index = |span: &Span| span.text(self.source).trim_end().ends_with("$index");
                let (indexes, others): (Vec<Span>, Vec<Span>) = parts()
                    .filter(|part| part.text(self.source).starts_with("let "))
                    .map(|part| Span { start: part.start + 4, end: part.end })
                    .flat_map(|list| split_top_level(self.source, list, b','))
                    .partition(is_index);
                let keys: Vec<Span> = parts()
                    .filter(|part| part.text(self.source).starts_with("track"))
                    .map(|part| Span { start: part.start + 5, end: part.end })
                    .collect();
                for declaration in indexes {
                    self.declaration(declaration);
                }
                for key in keys {
                    self.code.push("(");
                    self.content_with(key, false);
                    self.code.push(");\n");
                }
                for declaration in others {
                    self.declaration(declaration);
                }
                self.view(children);
                self.code.push("}\n}\n}\n");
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
                    let part = Span { start: part.trimmed(self.source).start, ..part };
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

    /// Opens a block with the value of a condition that has a name, and writes the `if`. Like in Angular the value comes
    /// first: what the condition says would change the types in it.
    fn value(&mut self, condition: Span, is_finished: bool) {
        self.code.push("{\n");
        if !is_finished {
            self.code.push("let __VLS_value: any = {};\n");
            self.condition(condition);
            return;
        }
        self.code.push(UNCHECKED.0);
        self.expression(condition);
        self.code.push(UNCHECKED.1);
        // The same code again, only for its problems.
        let (segments, uses) = (self.code.segments.len(), self.context_uses.len());
        self.condition(condition);
        for segment in &mut self.code.segments[segments..] {
            segment.features = Feature::None;
        }
        self.context_uses.truncate(uses);
    }

    /// Writes an `if` that, like Angular, does not report a value that is always true.
    fn condition(&mut self, condition: Span) {
        let start = condition.trimmed(self.source).start;
        self.code.push("if (");
        // A problem with the whole condition starts here.
        self.code.mapped("true && ", Span { start, end: start }, Kind::ATOM, Feature::None);
        self.expression(condition);
        self.code.push(") ");
    }

    /// Declares the names of a condition's value, in the block that depends on it.
    fn aliases(&mut self, names: &[Span], condition: Span, value: &str) {
        for &name in names {
            if is_identifier(name.text(self.source)) {
                self.derive(name, condition);
                self.declare(name);
                self.code.push(&format!(" = {value};\n"));
            }
        }
    }

    /// `name = value` of a loop's variables, or `name`.
    fn declaration(&mut self, span: Span) {
        let text = span.text(self.source);
        let equals = text.find('=').unwrap_or(text.len());
        let start = span.start as usize;
        let name = Span::new(start, start + equals).trimmed(self.source);
        let value = text.get(equals + 1..).unwrap_or_default().trim().trim_start_matches('$');
        self.constant(name, loop_variable(value));
    }

    /// Opens the two blocks of a loop over `item of list`.
    fn each(&mut self, head: Option<Span>) {
        self.code.push("{\n");
        let parts = head.and_then(|head| {
            let found = head.text(self.source).find(" of ")?;
            let start = head.start as usize;
            let item = Span::new(start, start + found).trimmed(self.source);
            is_identifier(item.text(self.source))
                .then(|| (item, Span::new(start + found + 4, head.end as usize)))
        });
        if let Some((item, list)) = parts {
            // The list is not about the item, which can have a name in it.
            self.code.push("const __VLS_list = __VLS_each");
            self.statement(list);
            // TypeScript has no hint for a variable of the loop itself.
            self.code.push("for (const __VLS_item of __VLS_list) {\n");
            let start = self.code.text.len() + "const ".len();
            self.declare(item);
            let name = self.code.text[start..].trim().to_string();
            self.code.push("= __VLS_item;\n");
            // For TypeScript a variable of a loop can be without a use if its name starts like this.
            if name.starts_with('_') {
                self.code.push(&format!("void {name};\n"));
            }
            self.derive(item, list);
        } else {
            if let Some(head) = head {
                self.statement(head);
            }
            self.code.push("{\n");
        }
        self.code.push("{\n");
    }

    /// Opens the blocks of `*ngIf="..."`, `*ngFor="..."` and the like, and returns how many.
    fn structural(&mut self, name: Span, value: Option<Span>) -> usize {
        let source = self.source;
        let directive = &name.text(source)[1..];
        let Microsyntax { inputs, variables } = microsyntax(source, directive, value);
        // `value as` still needs a name.
        for variable in variables.iter().filter(|variable| variable.name.start == variable.name.end)
        {
            self.statement(variable.name);
        }
        let find = |input: &str| {
            inputs.iter().position(|(name, _)| name.strip_prefix(directive) == Some(input))
        };
        match directive {
            "ngIf" => {
                let Some(condition) = find("").map(|i| inputs[i].1) else {
                    self.code.push("{\n");
                    for variable in &variables {
                        self.constant(variable.name, "{} as any");
                    }
                    return 1;
                };
                // Like in Angular, they are not about the names or what the condition says.
                for &(_, value) in &inputs[1..] {
                    self.statement(value);
                }
                let text = self.repeated(condition);
                if variables.is_empty() {
                    self.condition(condition);
                } else {
                    self.value(condition, text.is_some());
                }
                self.code.push("{\n");
                if let Some(text) = &text {
                    self.guards.push((format!("if (!({text}\n)) return;\n"), self.declared.len()));
                }
                let names: Vec<Span> = variables.iter().map(|variable| variable.name).collect();
                // The type that `NgIfContext` gives them.
                self.aliases(&names, condition, "__VLS_truthy(__VLS_value)");
                for variable in &variables {
                    if variable.member == "$implicit" || variable.key.is_some() {
                        self.context_names.push(variable.name);
                    }
                }
                if variables.is_empty() { 1 } else { 2 }
            }
            "ngFor" => {
                self.code.push("{\n");
                let list = find("Of");
                if let Some(list) = list {
                    self.code.push("const __VLS_list = ");
                    self.statement(inputs[list].1);
                }
                let mut items = variables.iter().filter(|variable| variable.member == "$implicit");
                let item = items.next().filter(|v| is_identifier(v.name.text(source)));
                if let Some(item) = item
                    && list.is_some()
                {
                    self.code.push("for (");
                    self.declare(item.name);
                    self.code.push(" of __VLS_each(__VLS_list)) ");
                }
                self.code.push("{\n");
                // Another `let` is the item, too.
                let first = item.map(|item| {
                    let text = item.name.text(source);
                    let prefix = self.prefixes(text).first().map_or("", |&(_, prefix)| prefix);
                    (item.name, format!("{prefix}{text}"))
                });
                for variable in &variables {
                    let value = match (variable.member.as_str(), &first) {
                        ("$implicit", Some((name, _))) if name.start == variable.name.start => {
                            continue;
                        }
                        ("$implicit", Some((_, item))) if list.is_some() => {
                            self.context_names.push(variable.name);
                            item
                        }
                        ("ngForOf", _) if list.is_some() => {
                            self.context_names.push(variable.name);
                            "__VLS_list!"
                        }
                        (member, _) => loop_variable(member),
                    };
                    self.constant(variable.name, value);
                }
                if let Some(list) = list {
                    for variable in &variables {
                        if matches!(variable.member.as_str(), "$implicit" | "ngForOf") {
                            self.derive(variable.name, inputs[list].1);
                        }
                    }
                }
                for (i, &(_, value)) in inputs.iter().enumerate() {
                    if Some(i) != list {
                        self.statement(value);
                    }
                }
                2
            }
            _ => self.directive(directive, &inputs, &variables),
        }
    }

    /// Opens the blocks of a directive that is not built into Angular's syntax. Its class says which types the variables
    /// have (`ngTemplateContextGuard`) and what is known where the template is shown (`ngTemplateGuard_input`).
    fn directive(
        &mut self,
        directive: &str,
        inputs: &[(String, Span)],
        variables: &[Variable],
    ) -> usize {
        let source = self.source;
        self.code.push("{\n");
        let inputs = match inputs {
            [(_, value), rest @ ..] if value.text(source).trim().is_empty() => rest,
            _ => inputs,
        };
        let mut values = String::new();
        for (i, (input, value)) in inputs.iter().enumerate() {
            if !variables.is_empty() {
                self.code.push(&format!("const __VLS_value{i} = "));
                let _ = write!(values, "{}: __VLS_value{i}, ", quoted(input));
            }
            self.statement(*value);
        }
        // Only a name can become narrower.
        let conditions: Vec<_> = inputs
            .iter()
            .filter(|(_, value)| {
                let text = value.text(source).trim_start();
                !text.starts_with(['"', '\'', '`', '[', '{'])
                    && pipes_of(source, *value).pipes.is_empty()
            })
            .filter_map(|(input, value)| Some((input, self.repeated(*value)?)))
            .collect();
        if variables.is_empty() && conditions.is_empty() {
            return 1;
        }
        if inputs.first().is_none_or(|(input, _)| input != directive) {
            // Like an attribute without a value.
            let _ = write!(values, "{}: \"\", ", quoted(directive));
        }
        // What the values have no part in is the same for all uses of the directive.
        let types = lookup("Directive", directive);
        let name = interface("Directive", directive);
        let mut context = format!("{name}_context");
        if !variables.is_empty() {
            self.share(format!(
                "const {name}_infer = __VLS_contextOf<{types}>()(__VLS_contextGuard<{types}>());\n"
            ));
            let is_shared = !values.contains("__VLS_value");
            if !is_shared {
                context = "__VLS_context".to_string();
            }
            let declaration = format!(
                "const {context} = {name}_infer({{ ...__VLS_inputs<{types}>(), {values}}});\n"
            );
            if is_shared {
                self.share(declaration);
            } else {
                self.code.push(&declaration);
            }
        }
        // What is known in the template is not after it.
        self.code.push("if (__VLS_shown) {\n");
        let has_conditions = !conditions.is_empty();
        for (input, text) in conditions {
            let stop = format!("{}_stop", interface("Directive", &format!("{directive} {input}")));
            let input = quoted(input);
            self.share(format!("declare const {stop}: __VLS_Stop<{types}, {input}>;\n"));
            self.share(format!("const {stop}_is = __VLS_guard<{types}, {input}>();\n"));
            let guard = format!(
                "if (!({text}\n)) {stop}();\nif (!{stop}_is(null!, ({text}\n))) __VLS_never();\n"
            );
            let start = self.code.len();
            self.code.push(&guard);
            self.expressions.push((start, self.code.len()));
            self.guards.push((guard, self.declared.len()));
        }
        // The conditions are not about the variables.
        self.code.push(if has_conditions { "{\n" } else { "" });
        for Variable { name, member, key } in variables {
            if !is_identifier(name.text(source)) {
                continue;
            }
            self.context_names.push(*name);
            self.declare(*name);
            self.code.push(&format!(" = {context}"));
            match key {
                Some(key) if is_identifier(member) => {
                    self.code.push(".");
                    self.code.copy(source, *key, Feature::All);
                    // Without the type of the context any member is right, too.
                    self.context_uses.push((*key, *key));
                }
                _ if is_identifier(member) => {
                    self.code.push(".");
                    self.code.mapped(member, *name, Kind::ATOM, Feature::None);
                    self.context_uses.push((*name, *name));
                }
                _ => self.code.push(&format!("[{}]", quoted(member))),
            }
            self.code.push(";\n");
        }
        2 + usize::from(has_conditions)
    }

    /// Adds a declaration to the module, once.
    fn share(&mut self, declaration: String) {
        if !self.shared.contains(&declaration) {
            self.shared.push(declaration);
        }
    }

    /// `const name = value`
    fn constant(&mut self, name: Span, value: &str) {
        if is_identifier(name.text(self.source)) {
            self.declare(name);
            self.code.push(&format!(" = {value};\n"));
        }
    }

    fn element(&mut self, element: &Element) {
        let source = self.source;
        let tag = element.tag.text(source);
        let depth = self.guards.len();
        let scope = (self.declared.len(), self.context_names.len(), self.reserved.len());
        let structural =
            element.attributes.iter().find(|(name, _)| name.text(source).starts_with('*'));
        let blocks = if let Some(&(name, value)) = structural {
            self.structural(name, value)
        } else {
            self.code.push("{\n");
            1
        };
        let is_view = structural.is_some() || tag == "ng-template";
        let mut seen: Vec<&str> = Vec::new();
        if structural.is_some() {
            let names = element.attributes.iter().map(|(name, _)| name.text(source));
            seen.extend(names.filter_map(|name| name.strip_prefix('#')));
            self.references(&element.children, &mut seen);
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
        let directives = self.hosts(element);
        for &(name, value) in &element.attributes {
            if let Some(directives) = directives
                && is_text(name.text(source))
            {
                self.text_attribute(element, directives, name, value);
            }
            if let Some(value) = value {
                self.attribute(element, name, value);
            }
        }
        if !is_view {
            // `@let` in an element is for the rest of the view.
            self.code.push("}\n");
            self.nodes(&element.children);
            return;
        }
        if structural.is_none() {
            self.view(&element.children);
        } else {
            self.nodes(&element.children);
        }
        self.code.push(&"}\n".repeat(blocks));
        self.guards.truncate(depth);
        self.declared.truncate(scope.0);
        self.context_names.truncate(scope.1);
        self.reserved.truncate(scope.2);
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

    /// Declares the interfaces of everything that can be on the element, once for all of its attributes. The names of
    /// bindings select, too. Returns the directives whose inputs can be attributes without brackets.
    fn hosts(&mut self, element: &Element) -> Option<&'static str> {
        let names = || element.attributes.iter().map(|(name, _)| name.text(self.source));
        let tag = element.tag.text(self.source);
        let component = if tag.contains('-') {
            quoted(&interface("Component", tag))
        } else {
            "never".to_string()
        };
        // Elements have the attributes of HTML, too, and the directive may not be in scope.
        let is_native = |name| {
            is_text(name) && (HTML_ATTRIBUTES.contains(&name) || MORE_ATTRIBUTES.contains(&name))
        };
        let mut directives = String::new();
        let mut of_text = String::new();
        for text in names() {
            let name = text.trim_matches(['[', ']', '(', ')']);
            if is_name(name) {
                let directive = format!("{} | ", quoted(&interface("Directive", name)));
                directives.push_str(&directive);
                if !is_native(text) {
                    of_text.push_str(&directive);
                }
            }
        }
        let has_text = tag != "ng-content"
            && (tag.contains('-') || !of_text.is_empty())
            && names().any(is_text);
        if !has_text && !names().any(|name| name.starts_with(['[', '(']) || name.starts_with("on-"))
        {
            return None;
        }
        self.code.push(&format!(
            "type __VLS_Component = {component};\ntype __VLS_Directives = {directives}never;\n"
        ));
        if !has_text {
            return None;
        }
        if of_text == directives {
            return Some("__VLS_Directives");
        }
        self.code.push(&format!("type __VLS_OfText = {of_text}never;\n"));
        Some("__VLS_OfText")
    }

    /// `name="value"` and `name`. If it is an input, Angular assigns the string to it.
    fn text_attribute(
        &mut self,
        element: &Element,
        directives: &str,
        name: Span,
        value: Option<Span>,
    ) {
        let key = name.text(self.source);
        let tag = element.tag.text(self.source);
        if tag.contains('-') && !matches!(key, "class" | "id" | "style" | "slot" | "ngProjectAs") {
            self.member(&lookup("Component", tag), name, 0);
        }
        let text = value.map_or("", |value| value.text(self.source));
        let is_bound = text.contains("{{");
        // Angular 20 binds `name` for `data-name="{{ value }}"`, Angular 22 does not. An entity stands for another text.
        let is_unknown = if is_bound { key.starts_with("data-") } else { text.contains('&') };
        if is_unknown {
            return;
        }
        self.code.push("(");
        match value {
            Some(value) if !is_bound => self.code.string(text, value),
            _ => self.code.push(if is_bound { "\"\" as string" } else { "\"\"" }),
        }
        self.code.push(" ");
        // Nothing else in a template gives the error of `satisfies`, which is at this word.
        let span = value.filter(|_| !text.is_empty()).unwrap_or(name);
        self.code.mapped("satisfies", span, Kind::ATOM, Feature::None);
        self.code
            .push(&format!(" __VLS_Input<__VLS_Component, {directives}, {}>);\n", quoted(key)));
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
        let is_empty = value.text(self.source).trim().is_empty();
        if !is_identifier(inner) || is_empty && brackets == 2 {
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
        if is_empty {
            self.code.push("(");
            self.code.mapped("undefined", value, Kind::ATOM, Feature::None);
            self.code.push(");\n");
        }
        self.statement(value);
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
            // Without content it can only be the element itself. Angular knows that since 20.2.
            let tag = element.tag.text(source);
            let has_target = VOID_ELEMENTS.contains(&tag)
                && !event.contains(':')
                && mentions(value.text(source), "target");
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
            self.code.push(&format!("__VLS_handler<{kind}>(($event"));
            self.type_hint(Span::new(
                name.start as usize,
                name.end as usize - usize::from(text.starts_with('(')),
            ));
            self.code.push(") => {\n");
            if has_target {
                self.code.push(&format!("__VLS_target<{}>($event.target);\n", quoted(tag)));
            }
            for (guard, at) in self.guards.clone() {
                if is_hidden(&guard, &self.declared[at..]) {
                    continue;
                }
                let start = self.code.len();
                self.code.push(&guard);
                self.expressions.push((start, self.code.len()));
            }
            self.content_with(value, false);
            self.end(value, "}");
            self.code.push(");\n");
        } else if text.starts_with('[') || text.starts_with("bind-") {
            // An animation can be named without a state.
            if !value.text(source).trim().is_empty() || !text.starts_with("[@") {
                self.input(element, name, value);
            }
        } else {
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

/// Whether an attribute of this name is no binding, declaration or note for translators.
fn is_text(name: &str) -> bool {
    !name.starts_with(['[', '(', '*', '#', '@'])
        && name != "i18n"
        && !["bind-", "bindon-", "on-", "let-", "ref-", "i18n-"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// What the names of elements, inputs and outputs are good for. They complete as HTML.
const LINK: Feature = Feature::All.difference(Feature::Completion);

/// Words that are names in a template but not in TypeScript.
const KEYWORDS: [&str; 27] = [
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do",
    "enum", "export", "extends", "finally", "for", "function", "import", "new", "return", "super",
    "switch", "throw", "try", "while", "with", "yield", "await",
];

/// Words that cannot be the name of a variable in a class, either.
const STRICT_KEYWORDS: [&str; 8] =
    ["implements", "interface", "let", "package", "private", "protected", "public", "static"];

/// Words that an element can be named by, as in `<input #in>`, though expressions cannot use that name.
const OPERATORS: [&str; 11] =
    ["else", "false", "if", "in", "instanceof", "null", "this", "true", "typeof", "var", "void"];

/// The names in an expression that `is_searched` is true for, and where they start, as in `delete.emit()`.
fn keyword_names(text: &str, is_searched: impl Fn(&str) -> bool) -> Vec<(usize, &str)> {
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
        if !is_key && !before.ends_with('.') && is_searched(&text[pos..pos + length]) {
            result.push((pos, &text[pos..pos + length]));
        }
        pos += length;
    }
    result
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// Whether something is missing after an operator, as in `user.` or `find(user && )`.
fn is_unfinished(text: &str) -> bool {
    let is_operator = |c| ".+-*%&|^?:<>=".contains(c);
    let mut quote = None;
    let mut last = ' ';
    let mut pattern = 0;
    for (i, c) in text.char_indices() {
        if i < pattern {
            continue;
        }
        if quote.is_some() {
            if quote == Some(c) && last != '\\' {
                quote = None;
                last = '"';
                continue;
            }
        } else if c.is_whitespace() {
            continue;
        } else if matches!(c, '"' | '\'' | '`') {
            quote = Some(c);
        } else if c == '/'
            && let Some(end) = angular_pattern_end(text, i)
        {
            pattern = end;
            // Not a division, if it is the end of a regular expression.
            last = ' ';
            continue;
        } else if matches!(c, ')' | ']' | '}' | ',' | ';') && is_operator(last)
            || c == '|' && last == '.'
        {
            return true;
        }
        last = c;
    }
    is_operator(last) || last == '/'
}

/// Whether the text has the name in it.
pub fn mentions(text: &str, name: &str) -> bool {
    text.split(|c| !is_word(c)).any(|word| word == name)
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
        && condition
            .split(|c| !is_word(c))
            .any(|word| declared.contains(&word.trim_start_matches("__VLS_")))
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

/// The names of the pipes in `span`, an expression or the value of a structural directive.
pub fn pipe_names(source: &str, span: Span) -> Vec<Span> {
    fn add(source: &str, expression: Expression, names: &mut Vec<Span>) {
        for pipe in expression.pipes {
            add(source, pipe.value, names);
            let name = pipe.name.text(source);
            // A word can follow: `list | async as name`.
            let length = name.find(|c| !is_word(c)).unwrap_or(name.len());
            if length > 0 {
                names.push(Span { end: pipe.name.start + length as u32, ..pipe.name });
            }
            for argument in pipe.arguments {
                add(source, argument, names);
            }
        }
    }
    let mut names = Vec::new();
    add(source, pipes_of(source, span), &mut names);
    names
}

/// Finds the pipes of an expression.
fn pipes_of(source: &str, span: Span) -> Expression {
    let mut pipes = Vec::new();
    if has_pipe(span.text(source)) {
        Pipes::new(source, span).list(&mut pipes);
    }
    Expression { span, pipes }
}

/// Reads expressions like Angular's parser, but only as far as it matters for where pipes start and end.
struct Pipes<'a> {
    /// The source up to the end of the expression.
    bytes: &'a [u8],
    source: &'a str,
    /// Where the expression starts.
    start: usize,
    pos: usize,
    depth: usize,
}

impl<'a> Pipes<'a> {
    fn new(source: &'a str, span: Span) -> Self {
        let start = span.start as usize;
        let bytes = &source.as_bytes()[..span.end as usize];
        Pipes { bytes, source, start, pos: start, depth: 0 }
    }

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
                b'/' if self.pattern() => {}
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

    fn rest(&self) -> &str {
        &self.source[self.pos.min(self.bytes.len())..self.bytes.len()]
    }

    fn space(&mut self) {
        self.pos += self.rest().len() - self.rest().trim_start().len();
    }

    /// Skips the word if it is the next one.
    fn word(&mut self, word: &str) -> bool {
        self.space();
        let is_next = self.rest().strip_prefix(word).is_some_and(|rest| !rest.starts_with(is_word));
        if is_next {
            self.pos += word.len();
        }
        is_next
    }

    /// The name of a variable or a member of a structural directive's context.
    fn key(&mut self) -> Span {
        self.space();
        let start = self.pos;
        let rest = self.rest();
        self.pos += rest.find(|c| !is_word(c) && c != '-').unwrap_or(rest.len());
        Span::new(start, self.pos)
    }

    /// The value for an input of a structural directive, and its name after `as`.
    fn binding(&mut self, input: String, result: &mut Microsyntax) {
        self.space();
        if self.peek() == Some(b':') {
            self.pos += 1;
        }
        let start = self.pos;
        if !self.word("let") && !self.word("as") {
            self.pos = start;
            self.value();
            result.inputs.push((input.clone(), Span::new(start, self.pos)));
        } else {
            self.pos = start;
        }
        if self.word("as") {
            let name = self.key();
            result.variables.push(Variable { name, member: input, key: None });
        }
    }

    /// Skips an expression that a word can follow: `list | slice: 1 as name`.
    fn value(&mut self) {
        // Whether the next word is not a part of the expression.
        let mut is_complete = false;
        while let Some(byte) = self.peek() {
            let next = self.rest().chars().next().unwrap_or_default();
            if next.is_whitespace() {
                self.pos += next.len_utf8();
            } else if is_word(next) {
                let rest = self.rest();
                let word = &rest[..rest.find(|c| !is_word(c)).unwrap_or(rest.len())];
                let before = self.bytes[..self.pos].trim_ascii_end();
                let is_member = before.ends_with(b".") && !before.ends_with(b"...");
                let is_operator = !is_member && matches!(word, "in" | "instanceof");
                if is_complete && !is_operator {
                    return;
                }
                is_complete = is_member || !is_operator && !matches!(word, "typeof" | "void");
                self.pos += word.len();
            } else {
                match byte {
                    b';' | b',' | b')' | b']' | b'}' => return,
                    b'"' | b'\'' | b'`' => {
                        self.string(byte, &mut Vec::new());
                        is_complete = true;
                    }
                    b'(' | b'[' | b'{' => {
                        self.pos += 1;
                        self.list(&mut Vec::new());
                        self.pos += 1;
                        is_complete = true;
                    }
                    // `/,/.test(value)`
                    b'/' if self.pattern() => is_complete = true,
                    // `value!`
                    b'!' if is_complete && self.bytes.get(self.pos + 1) != Some(&b'=') => {
                        self.pos += 1;
                    }
                    _ => {
                        self.pos += next.len_utf8();
                        is_complete = false;
                    }
                }
            }
        }
        self.pos = self.pos.min(self.bytes.len());
    }

    /// Skips the regular expression that starts here, if one does.
    fn pattern(&mut self) -> bool {
        let code = &self.source[self.start..self.bytes.len()];
        let end = angular_pattern_end(code, self.pos - self.start);
        self.pos = end.map_or(self.pos, |end| self.start + end);
        end.is_some()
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

/// What the value of a structural directive says: `*directive="value as name; let name = key; key: value"`.
#[derive(Default)]
struct Microsyntax {
    /// Inputs of the directive and what they are bound to. The first can be blank.
    inputs: Vec<(String, Span)>,
    variables: Vec<Variable>,
}

/// A name for a member of the directive's context, and where the template names the member.
struct Variable {
    name: Span,
    member: String,
    key: Option<Span>,
}

/// Reads the value of a structural directive like Angular's parser. Separators are optional.
fn microsyntax(source: &str, directive: &str, value: Option<Span>) -> Microsyntax {
    let mut result = Microsyntax::default();
    let Some(span) = value else {
        return result;
    };
    let mut scanner = Pipes::new(source, span);
    scanner.binding(directive.to_string(), &mut result);
    loop {
        scanner.space();
        let Some(byte) = scanner.peek() else {
            return result;
        };
        if matches!(byte, b';' | b',') {
            scanner.pos += 1;
            continue;
        }
        if scanner.word("let") {
            let name = scanner.key();
            scanner.space();
            let key = (scanner.peek() == Some(b'=')).then(|| {
                scanner.pos += 1;
                scanner.key()
            });
            let member = key.map_or("$implicit", |key| key.text(source)).to_string();
            result.variables.push(Variable { name, member, key });
            continue;
        }
        let key = scanner.key();
        let text = key.text(source);
        if text.is_empty() {
            // A mistake, or something still being written.
            scanner.pos += scanner.rest().chars().next().map_or(1, char::len_utf8);
        } else if scanner.word("as") {
            let name = scanner.key();
            result.variables.push(Variable { name, member: text.to_string(), key: Some(key) });
        } else {
            scanner.binding(format!("{directive}{}", capitalize(text)), &mut result);
        }
    }
}

/// The value of a member of the context of `*ngFor` or `@for`, other than the item.
fn loop_variable(member: &str) -> &'static str {
    match member {
        "index" | "count" => "0 as number",
        "first" | "last" | "even" | "odd" => "false as boolean",
        _ => "{} as any",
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
                let mut scanner = Pipes::new(source, Span::new(pos, end));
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
