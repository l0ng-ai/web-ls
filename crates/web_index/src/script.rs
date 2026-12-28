//! The class names scripts use: JSX `className` values and properties of imported CSS Modules.

use memchr::memmem;
use rustc_hash::FxHashMap;
use tsrs_ast::{self as ast, Kind, Node, SourceFile, SourceFileParseOptions};
use tsrs_core::P;
use tsrs_core::arena::Region;
use tsrs_core::tspath;
use tsrs_scanner::get_token_pos_of_node;
use web_syntax::{Fact, NameKind, Role, Span};

/// The style names in a script, and the specifiers of the CSS Modules it imports.
#[derive(Default)]
pub struct ScriptFacts {
    pub facts: Vec<Fact>,
    pub imports: Vec<Box<str>>,
}

/// A script that cannot have JSX, and so has style names only if it imports a CSS Module.
pub fn is_plain_script(path: &str) -> bool {
    [".ts", ".mts", ".cts"].iter().any(|extension| path.ends_with(extension))
}

/// Whether the script can contain style names.
pub fn is_relevant(path: &str, text: &str) -> bool {
    let contains = |needle: &str| memmem::find(text.as_bytes(), needle.as_bytes()).is_some();
    [".module.css", ".module.scss", ".module.less"].into_iter().any(contains)
        || !is_plain_script(path) && ["className", "class="].into_iter().any(contains)
}

/// Parses `text` only if it can contain style names, and frees the tree before returning.
pub fn scan(path: &str, text: &str) -> ScriptFacts {
    if !is_relevant(path, text) {
        return ScriptFacts::default();
    }
    let region = Region::new(text.len() * 8);
    let facts = {
        let _scope = region.enter();
        let file = tsrs_parser::parse_source_file(
            SourceFileParseOptions {
                file_name: path.to_string(),
                path: tspath::to_path(path, "/", true),
                ..Default::default()
            },
            text,
            tsrs_core::get_script_kind_from_file_name(path),
        );
        let text_index = file.text_index.get();
        region.on_free(Box::new(move || ast::unregister_source_text(text_index)));
        collect(file)
    };
    drop(region);
    facts
}

/// The style names in a parsed file. The result does not refer to the tree.
pub fn collect(file: P<SourceFile>) -> ScriptFacts {
    let mut collector =
        Collector { file, bindings: FxHashMap::default(), result: ScriptFacts::default() };
    for &statement in file.statements().nodes() {
        collector.import(statement);
    }
    let mut stack = vec![file.as_node()];
    while let Some(node) = stack.pop() {
        collector.visit(node);
        node.for_each_child(&mut |child| {
            stack.push(child);
            false
        });
    }
    collector.result
}

struct Collector {
    file: P<SourceFile>,
    /// Names bound to a CSS Module, with its index in `imports`.
    bindings: FxHashMap<&'static str, u32>,
    result: ScriptFacts,
}

pub fn is_css_module(path: &str) -> bool {
    [".module.css", ".module.scss", ".module.less"].iter().any(|suffix| path.ends_with(suffix))
}

impl Collector {
    fn import(&mut self, statement: P<Node>) {
        if statement.kind() != Kind::ImportDeclaration {
            return;
        }
        let declaration = statement.as_import_declaration();
        let specifier = declaration.module_specifier;
        if specifier.kind() != Kind::StringLiteral || !is_css_module(specifier.text()) {
            return;
        }
        let Some(clause) = declaration.import_clause else {
            return;
        };
        let clause = clause.as_import_clause();
        let namespace = clause
            .named_bindings
            .filter(|bindings| bindings.kind() == Kind::NamespaceImport)
            .and_then(|bindings| bindings.name());
        let index = self.result.imports.len() as u32;
        self.result.imports.push(specifier.text().into());
        for name in [clause.name, namespace].into_iter().flatten() {
            self.bindings.insert(name.text(), index);
        }
    }

    fn visit(&mut self, node: P<Node>) {
        match node.kind() {
            Kind::JsxAttribute => {
                let attribute = node.as_jsx_attribute();
                if attribute.name.kind() == Kind::Identifier
                    && matches!(attribute.name.text(), "className" | "class")
                    && let Some(value) = attribute.initializer
                {
                    self.class_value(value);
                }
            }
            Kind::PropertyAccessExpression => {
                let access = node.as_property_access_expression();
                if let Some(import) = self.module_of(access.expression)
                    && access.name.kind() == Kind::Identifier
                {
                    self.push(access.name.text(), self.span(access.name), Some(import));
                }
            }
            Kind::ElementAccessExpression => {
                let access = node.as_element_access_expression();
                if let Some(import) = self.module_of(access.expression)
                    && let Some((span, text)) = self.string(access.argument_expression)
                {
                    self.push(text, span, Some(import));
                }
            }
            _ => {}
        }
    }

    fn module_of(&self, expression: P<Node>) -> Option<u32> {
        if expression.kind() != Kind::Identifier {
            return None;
        }
        self.bindings.get(expression.text()).copied()
    }

    fn span(&self, node: P<Node>) -> Span {
        Span {
            start: get_token_pos_of_node(node, self.file, false),
            end: node.end().expect_source("the node is written in the file"),
        }
    }

    /// The content of a string literal that is written without escapes, so offsets in it are offsets in the file.
    fn string(&self, node: P<Node>) -> Option<(Span, &'static str)> {
        if !matches!(node.kind(), Kind::StringLiteral | Kind::NoSubstitutionTemplateLiteral) {
            return None;
        }
        let span = self.span(node);
        let content = Span { start: span.start + 1, end: span.end.checked_sub(1)? };
        let text = content.text(self.file.text());
        (text == node.text()).then_some((content, text))
    }

    fn push(&mut self, name: &str, span: Span, import: Option<u32>) {
        self.result.facts.push(Fact {
            kind: NameKind::Class,
            role: Role::Use,
            span,
            name: name.into(),
            exact: true,
            import,
        });
    }

    fn words(&mut self, content: Span) {
        let source = self.file.text();
        for (span, word) in web_syntax::html::words(source, content) {
            self.push(word, span, None);
        }
    }

    /// The names in the parts of an expression that become the attribute's value. A condition's strings do not.
    fn class_value(&mut self, value: P<Node>) {
        let mut stack = vec![value];
        while let Some(node) = stack.pop() {
            match node.kind() {
                Kind::StringLiteral | Kind::NoSubstitutionTemplateLiteral => {
                    if let Some((content, _)) = self.string(node) {
                        self.words(content);
                    }
                }
                Kind::TemplateExpression => {
                    let template = node.as_template_expression();
                    self.template_part(template.head);
                    for &span in template.template_spans.nodes() {
                        let span = span.as_template_span();
                        stack.push(span.expression);
                        self.template_part(span.literal);
                    }
                }
                Kind::JsxExpression
                | Kind::ParenthesizedExpression
                | Kind::AsExpression
                | Kind::SatisfiesExpression
                | Kind::NonNullExpression => stack.extend(node.expression()),
                Kind::ConditionalExpression => {
                    let conditional = node.as_conditional_expression();
                    stack.extend([conditional.when_true, conditional.when_false]);
                }
                Kind::BinaryExpression => {
                    let binary = node.as_binary_expression();
                    match binary.operator_token.kind() {
                        Kind::AmpersandAmpersandToken => stack.push(binary.right.get()),
                        Kind::BarBarToken | Kind::QuestionQuestionToken => {
                            stack.extend([binary.left, binary.right.get()]);
                        }
                        _ => {}
                    }
                }
                // `clsx("a", { b: active })`
                Kind::CallExpression => stack.extend(node.arguments()),
                Kind::ArrayLiteralExpression => stack.extend(node.elements()),
                Kind::ObjectLiteralExpression => {
                    for name in node.properties().iter().filter_map(|property| property.name()) {
                        if name.kind() == Kind::StringLiteral {
                            stack.push(name);
                        } else if name.kind() == Kind::Identifier
                            && name.parent().is_some_and(|p| p.kind() == Kind::PropertyAssignment)
                        {
                            self.push(name.text(), self.span(name), None);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The whole words of a template's text; one that touches a `${}` is only a part of a name.
    fn template_part(&mut self, part: P<Node>) {
        let source = self.file.text();
        let span = self.span(part);
        let closing = if part.kind() == Kind::TemplateTail { 1 } else { 2 };
        let mut content = Span {
            start: span.start + 1,
            end: span.end.saturating_sub(closing).max(span.start + 1),
        };
        let text = content.text(source);
        if text.contains('\\') {
            return;
        }
        if part.kind() != Kind::TemplateHead {
            let skipped = text.find(|c: char| c.is_ascii_whitespace()).unwrap_or(text.len());
            content.start += skipped as u32;
        }
        if part.kind() != Kind::TemplateTail {
            let text = content.text(source);
            let kept = text.rfind(|c: char| c.is_ascii_whitespace()).map_or(0, |i| i + 1);
            content.end = content.start + kept as u32;
        }
        self.words(content);
    }
}

/// The specifier of the CSS Module `name` is imported from.
pub fn css_module_binding(file: P<SourceFile>, name: &str) -> Option<&'static str> {
    let mut collector =
        Collector { file, bindings: FxHashMap::default(), result: ScriptFacts::default() };
    file.statements().nodes().iter().find_map(|&statement| {
        collector.import(statement);
        collector
            .bindings
            .contains_key(name)
            .then(|| statement.as_import_declaration().module_specifier.text())
    })
}
