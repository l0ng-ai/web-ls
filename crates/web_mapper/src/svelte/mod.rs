//! Svelte components.
//!
//! The generated module has the markup first, as a function that is never called, then the snippets the scripts can
//! use, the component's type, and the scripts as they are. The markup uses the scripts' variables directly.

mod markup;
mod template;

use std::fmt::Write as _;

use rustc_hash::FxHashSet;
use tsrs_ast::{Kind as SyntaxKind, Node as SyntaxNode, SourceFile};
use tsrs_core::{P, ScriptKind};
use tsrs_scanner::get_token_pos_of_node;
use tsrs_spanmap::{Feature, Kind};

use crate::code::{Code, Edit, LINK, Piece, Span};
use crate::expression::{is_identifier, quoted};
use crate::scope::{declared_names, free_names};
use crate::{Output, export_name, with_syntax_tree};
use markup::Generator;
use template::{Attribute, Element, Node, Part, Snippet};

const HELPERS: &str = "\
type __VLS_Any<T> = 0 extends 1 & T ? true : false;
type __VLS_Events = { [K in `on:${string}`]?: ((event: CustomEvent<any>) => any) | null };
declare const __VLS_native: { [K in keyof import(\"svelte/elements\").SvelteHTMLElements]: (props: import(\"svelte/elements\").SvelteHTMLElements[K] & Record<string, unknown>) => any };
declare function __VLS_use<T>(component: T): __VLS_Any<T> extends true ? (internals: any, props: Record<string, any>) => any : T extends new (options: infer O) => infer I ? (internals: any, props: (O extends { props?: infer P } ? P : {}) & __VLS_Events & Record<string, unknown>) => I : T extends (...args: any) => any ? T : (internals: any, props: Record<string, any>) => any;
declare function __VLS_dom<K extends string>(tag: K): K extends keyof HTMLElementTagNameMap ? HTMLElementTagNameMap[K] : K extends keyof SVGElementTagNameMap ? SVGElementTagNameMap[K] : any;
declare function __VLS_each<T>(list: T): __VLS_Any<T> extends true ? any[] : NonNullable<T> extends ArrayLike<infer U> ? U[] : NonNullable<T> extends Iterable<infer U> ? U[] : never[];
declare function __VLS_awaited<T>(promise: T): Awaited<T>;
type __VLS_Stored<T> = __VLS_Any<T> extends true ? any : NonNullable<T> extends { subscribe(run: (value: infer V) => void, ...rest: any[]): any } ? V : never;
";

const RUNES: [&str; 7] =
    ["$state", "$derived", "$effect", "$props", "$bindable", "$inspect", "$host"];

type Range = (u32, u32);

pub fn generate(file_name: &str, source: &str) -> Output {
    let nodes = template::parse(source);
    let scripts: Vec<&Element> = nodes
        .iter()
        .filter_map(|node| match node {
            Node::Element(element) if element.tag.text(source) == "script" => Some(element),
            _ => None,
        })
        .collect();
    let is_module = |script: &&&Element| {
        script.value(source, "module").is_some()
            || script.value(source, "context") == Some("module")
    };
    let module = scripts.iter().find(is_module).copied();
    let instance = scripts.iter().find(|script| !is_module(script)).copied();
    let is_typescript = scripts
        .iter()
        .any(|script| matches!(script.value(source, "lang"), Some("ts" | "typescript")));
    let generic = instance.and_then(|script| generic_parameters(script, source));

    let mut generator = Generator::new(source);
    generator.code.push(HELPERS);
    generator.code.push("async function __VLS_template() {\n");
    let mut shared: Vec<&Snippet> = Vec::new();
    for node in &nodes {
        match node {
            Node::Snippet(snippet) => shared.push(snippet),
            node => generator.nodes(std::slice::from_ref(node)),
        }
    }
    generator.code.push("}\n");
    for snippet in shared {
        generator.code.push("function ");
        generator.code.copy(source, snippet.name, Feature::All);
        generator.snippet(snippet, false);
    }
    let mut code = generator.code;
    let types = code.len();
    let instance = instance.map(|script| push_script(&mut code, source, script));
    let instance_end = code.len();
    if let Some(script) = module {
        push_script(&mut code, source, script);
    }

    let edits = with_syntax_tree(file_name, &code.text, ".ts", ScriptKind::TS, |file| {
        let mut script = Script::new(file, &code, is_typescript);
        script.analyze(instance);
        let mut edits = Vec::new();
        let mut pieces = script.stores();
        pieces.extend(script.declarations(generic.is_some()));
        if let Some(generic) = generic {
            let start = script.generic_start(source, generic, &mut edits);
            let at = HELPERS.len() as u32;
            edits.insert(0, Edit { start: at, end: at, pieces: start });
            let end = "return {} as { props: __VLS_Props; exports: __VLS_Exports };\n})()) => ({} as \
                       typeof __VLS_setup[\"exports\"]);\nexport default __VLS_export;\n";
            edits.push(Edit {
                start: instance_end,
                end: instance_end,
                pieces: vec![Piece::Text(end.to_string())],
            });
        } else {
            pieces.push(Piece::Text("\nexport default __VLS_export;\n".to_string()));
        }
        edits.push(Edit { start: types, end: types, pieces });
        edits.append(&mut script.edits);
        edits
    });
    Output {
        code: code.edited(edits).without_unused(HELPERS.len()),
        extension: ".ts",
        is_checked: is_typescript || scripts.is_empty(),
    }
}

fn push_script(code: &mut Code, source: &str, script: &Element) -> Range {
    let start = code.len();
    code.copy(source, script.content, Feature::All);
    let end = code.len();
    code.push("\n;\n");
    (start, end)
}

/// `<script generics="T extends string">`
fn generic_parameters(script: &Element, source: &str) -> Option<Span> {
    script.attributes.iter().find_map(|attribute| match attribute {
        Attribute::Named { name, value: Some(value) } if name.text(source) == "generics" => {
            match value.as_slice() {
                [Part::Text(span)] if !span.text(source).trim().is_empty() => Some(*span),
                _ => None,
            }
        }
        _ => None,
    })
}

/// What a component's instance script declares.
struct Script<'a> {
    file: P<SourceFile>,
    code: &'a Code,
    is_typescript: bool,
    bindings: FxHashSet<&'static str>,
    /// `export let`: the name others use, the variable, and whether it can be left out.
    properties: Vec<(&'static str, &'static str, bool)>,
    exports: Vec<(&'static str, &'static str)>,
    /// The type of `$props()`.
    props: Option<String>,
    has_runes: bool,
    imports: Vec<P<SyntaxNode>>,
    /// Types moved out of the script to where the component's type can use them.
    moved: Vec<Piece>,
    edits: Vec<Edit>,
}

impl<'a> Script<'a> {
    fn new(file: P<SourceFile>, code: &'a Code, is_typescript: bool) -> Script<'a> {
        Script {
            file,
            code,
            is_typescript,
            bindings: FxHashSet::default(),
            properties: Vec::new(),
            exports: Vec::new(),
            props: None,
            has_runes: false,
            imports: Vec::new(),
            moved: Vec::new(),
            edits: Vec::new(),
        }
    }

    fn range(&self, node: P<SyntaxNode>) -> Range {
        let start = get_token_pos_of_node(node, self.file, false);
        (start, node.end().source_offset().unwrap_or_default().max(start))
    }

    fn text(&self, node: P<SyntaxNode>) -> &'a str {
        let (start, end) = self.range(node);
        &self.code.text[start as usize..end as usize]
    }

    fn analyze(&mut self, instance: Option<Range>) {
        let mut reactive = Vec::new();
        for &statement in self.file.statements().nodes() {
            let (start, end) = self.range(statement);
            let is_instance = instance.is_some_and(|(from, to)| start >= from && start < to);
            declared_names(statement, &mut |name| {
                self.bindings.insert(name.text());
            });
            if !is_instance {
                continue;
            }
            match statement.kind() {
                SyntaxKind::ImportDeclaration => self.imports.push(statement),
                SyntaxKind::VariableStatement => self.variables(statement),
                SyntaxKind::FunctionDeclaration | SyntaxKind::ClassDeclaration => {
                    if let Some(name) = statement.name()
                        && self.text(statement).starts_with("export")
                    {
                        self.exports.push((name.text(), name.text()));
                        self.remove_export(statement);
                    }
                }
                // `export { variable as name }`
                SyntaxKind::ExportDeclaration => {
                    let Some(clause) = statement.as_export_declaration().export_clause else {
                        continue;
                    };
                    if clause.kind() != SyntaxKind::NamedExports {
                        continue;
                    }
                    for specifier in clause.elements() {
                        if let Some(name) = specifier.name() {
                            let variable = specifier.property_name().unwrap_or(name);
                            self.properties.push((name.text(), variable.text(), true));
                        }
                    }
                    self.edits.push(Edit { start, end, pieces: Vec::new() });
                }
                SyntaxKind::LabeledStatement => reactive.push(statement),
                _ => {}
            }
        }
        for statement in reactive {
            self.reactive(statement);
        }
    }

    /// The generated module exports the component only.
    fn remove_export(&mut self, statement: P<SyntaxNode>) {
        let (start, _) = self.range(statement);
        if self.text(statement).starts_with("export") {
            self.edits.push(Edit { start, end: start + 6, pieces: Vec::new() });
        }
    }

    fn variables(&mut self, statement: P<SyntaxNode>) {
        let list = statement.as_variable_statement().declaration_list;
        let is_exported = self.text(statement).starts_with("export");
        let is_property = self.text(list).starts_with("let") || self.text(list).starts_with("var");
        for &declaration in list.as_variable_declaration_list().declarations.nodes() {
            let Some(name) = declaration.name() else {
                continue;
            };
            let initializer = declaration.initializer();
            if is_exported && name.kind() == SyntaxKind::Identifier {
                if is_property {
                    let is_optional = initializer.is_some();
                    self.properties.push((name.text(), name.text(), is_optional));
                    // It is assigned from outside.
                    if !is_optional && declaration.type_node().is_some() {
                        let (_, end) = self.range(name);
                        let pieces = vec![Piece::Text("!".to_string())];
                        self.edits.push(Edit { start: end, end, pieces });
                    }
                } else {
                    self.exports.push((name.text(), name.text()));
                }
            }
            let is_props = initializer.is_some_and(|value| {
                value.kind() == SyntaxKind::CallExpression
                    && value.expression().is_some_and(|callee| {
                        callee.kind() == SyntaxKind::Identifier && callee.text() == "$props"
                    })
            });
            if is_props {
                self.has_runes = true;
                if let Some(kind) = declaration.type_node() {
                    self.move_type(kind);
                } else if let Some(props) = self.untyped_props(statement, name) {
                    let (_, end) = self.range(name);
                    self.edits.push(Edit {
                        start: end,
                        end,
                        pieces: vec![Piece::Text(": __VLS_Props".to_string())],
                    });
                    self.props = Some(props);
                }
            }
        }
        if is_exported {
            self.remove_export(statement);
        }
    }

    /// The type of `$props()` without an annotation: that of a `@type` comment, which the generated module ignores
    /// since it is TypeScript, or what the defaults tell.
    fn untyped_props(&self, statement: P<SyntaxNode>, name: P<SyntaxNode>) -> Option<String> {
        if !self.is_typescript
            && let Some(comment) = self.type_comment(statement)
        {
            return Some(comment);
        }
        if name.kind() != SyntaxKind::ObjectBindingPattern {
            return None;
        }
        let mut fields = String::new();
        for binding in name.elements() {
            let Some(key) = binding.property_name().or_else(|| binding.name()) else {
                continue;
            };
            if key.kind() != SyntaxKind::Identifier {
                continue;
            }
            let Some(value) = binding.initializer() else {
                continue;
            };
            let ty = match value.kind() {
                SyntaxKind::StringLiteral | SyntaxKind::NoSubstitutionTemplateLiteral => "string",
                SyntaxKind::NumericLiteral => "number",
                SyntaxKind::TrueKeyword | SyntaxKind::FalseKeyword => "boolean",
                _ => continue,
            };
            let _ = write!(fields, "{}?: {ty}; ", key.text());
        }
        (!fields.is_empty()).then(|| format!("{{ {fields}[key: string]: any }}"))
    }

    /// The type in the statement's `/** @type {...} */`.
    fn type_comment(&self, statement: P<SyntaxNode>) -> Option<String> {
        let kind = statement.jsdoc(Some(self.file.get())).iter().find_map(|doc| {
            let tags = doc.as_jsdoc().tags?;
            let tag = tags.nodes().iter().find(|tag| tag.kind() == SyntaxKind::JSDocTypeTag)?;
            Some(tag.as_jsdoc_type_tag().type_expression.as_jsdoc_type_expression().type_)
        })?;
        let mut lines = self.text(kind).lines();
        let mut text = lines.next().filter(|line| !line.is_empty())?.to_string();
        for line in lines {
            // Each line of the comment can start with a star. The lines stay apart: one can end in a comment.
            let line = line.trim_start();
            text.push('\n');
            text.push_str(line.strip_prefix('*').unwrap_or(line));
        }
        // Another comment at the end would hide what follows.
        text.push('\n');
        Some(text)
    }

    /// Declares the type of the properties where the component's type can use it.
    fn move_type(&mut self, kind: P<SyntaxNode>) {
        let (start, end) = self.range(kind);
        if kind.kind() == SyntaxKind::TypeReference {
            self.props = Some(self.text(kind).to_string());
        } else if let Some((span, features)) = self.code.source_of(start, end) {
            self.props = Some("__VLS_OwnProps".to_string());
            self.edits.push(Edit {
                start,
                end,
                pieces: vec![Piece::Text("__VLS_OwnProps".to_string())],
            });
            self.moved = vec![
                Piece::Text("type __VLS_OwnProps = ".to_string()),
                Piece::Source {
                    text: self.text(kind).to_string(),
                    span,
                    kind: Kind::VERBATIM,
                    features,
                },
                Piece::Text(";\n".to_string()),
            ];
        }
    }

    /// `$: name = value` declares the name if nothing else does.
    fn reactive(&mut self, statement: P<SyntaxNode>) {
        let labeled = statement.as_labeled_statement();
        if labeled.label.text() != "$"
            || labeled.statement.kind() != SyntaxKind::ExpressionStatement
        {
            return;
        }
        let Some(assignment) = labeled
            .statement
            .expression()
            .filter(|expression| expression.kind() == SyntaxKind::BinaryExpression)
            .map(|expression| expression.as_binary_expression())
        else {
            return;
        };
        if assignment.operator_token.kind() != SyntaxKind::EqualsToken
            || assignment.left.kind() != SyntaxKind::Identifier
            || !self.bindings.insert(assignment.left.text())
        {
            return;
        }
        let (start, _) = self.range(assignment.left);
        let pieces = vec![Piece::Text(";var ".to_string())];
        self.edits.push(Edit { start, end: start, pieces });
    }

    /// Declares `$store` for each store the file reads that way.
    fn stores(&self) -> Vec<Piece> {
        let mut names: Vec<&'static str> = Vec::new();
        let mut links = vec![Piece::Text("function __VLS_stores() {\n[".to_string())];
        free_names(self.file.as_node(), &mut |free| {
            let Some(store) = free.node.text().strip_prefix('$') else {
                return;
            };
            if !self.bindings.contains(store) || RUNES.contains(&free.node.text()) {
                return;
            }
            if !names.contains(&store) {
                names.push(store);
            }
            let end = free.node.end().source_offset().unwrap_or_default();
            if let Some((span, _)) = self.code.source_of(end - store.len() as u32, end) {
                links.push(Piece::Source {
                    text: store.to_string(),
                    span,
                    kind: Kind::VERBATIM,
                    features: LINK,
                });
                links.push(Piece::Text(", ".to_string()));
            }
        });
        if names.is_empty() {
            return Vec::new();
        }
        let mut text = String::new();
        for name in names {
            let _ = writeln!(text, "var ${name}: __VLS_Stored<typeof {name}> = {{}} as any;");
        }
        links.push(Piece::Text("];\n}\n".to_string()));
        links.push(Piece::Text(text));
        links
    }

    fn declarations(&mut self, is_generic: bool) -> Vec<Piece> {
        let mut pieces = std::mem::take(&mut self.moved);
        let mut text = String::new();
        let key = |name: &str| {
            if is_identifier(name) { name.to_string() } else { quoted(name) }
        };
        let props = match &self.props {
            Some(props) => props.clone(),
            None if self.has_runes => "Record<string, any>".to_string(),
            None => {
                let mut props = "{ children?: any;".to_string();
                for (name, variable, is_optional) in &self.properties {
                    let mark = if *is_optional { "?" } else { "" };
                    let _ = write!(props, " {}{mark}: typeof {variable};", key(name));
                }
                props.push_str(" } & __VLS_Events");
                props
            }
        };
        let _ = writeln!(text, "type __VLS_Props = {props};");
        text.push_str("type __VLS_Exports = {");
        for (name, variable) in &self.exports {
            let _ = write!(text, " {}: typeof {variable};", key(name));
        }
        text.push_str(" };\n");
        if is_generic {
            pieces.push(Piece::Text(text));
            return pieces;
        }
        text.push_str("declare const ");
        pieces.push(Piece::Text(text));
        pieces.push(export_name());
        pieces.push(Piece::Text(
            ": import(\"svelte\").Component<__VLS_Props, __VLS_Exports, string>;".to_string(),
        ));
        pieces
    }

    /// Starts the function that has the type parameters, after the imports.
    fn generic_start(&mut self, source: &str, generic: Span, edits: &mut Vec<Edit>) -> Vec<Piece> {
        let mut start = Vec::new();
        for import in std::mem::take(&mut self.imports) {
            let (from, to) = self.range(import);
            if let Some((span, features)) = self.code.source_of(from, to) {
                start.push(Piece::Source {
                    text: span.text(source).to_string(),
                    span,
                    kind: Kind::VERBATIM,
                    features,
                });
                start.push(Piece::Text(";\n".to_string()));
                edits.push(Edit { start: from, end: to, pieces: Vec::new() });
            }
        }
        start.push(Piece::Text("const ".to_string()));
        start.push(export_name());
        start.push(Piece::Text(" = <".to_string()));
        let text = generic.text(source).trim_end().trim_end_matches(',');
        start.push(Piece::Source {
            text: text.to_string(),
            span: Span { start: generic.start, end: generic.start + text.len() as u32 },
            kind: Kind::VERBATIM,
            features: Feature::All,
        });
        start.push(Piece::Text(
            ",>(__VLS_internals: any, __VLS_properties: typeof __VLS_setup[\"props\"], __VLS_setup = (() => {\n"
                .to_string(),
        ));
        start
    }
}
