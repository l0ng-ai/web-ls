//! What a component's scripts declare, and the types of the component that follow from it.

use std::fmt::Write as _;

use rustc_hash::FxHashSet;
use tsrs_ast::{self as ast, Kind, Node, SourceFile};
use tsrs_core::P;
use tsrs_scanner::get_token_pos_of_node;
use tsrs_spanmap::{Feature, Kind as MapKind};

use super::property_key;
use super::template::Element;
use crate::code::{Code, Edit, Piece, Span};
use crate::expression::quoted;
use crate::scope::declared_names;
use crate::{export, export_name, export_with_type};

/// The script blocks of a file.
pub struct Blocks<'a> {
    pub normal: Option<&'a Element>,
    pub setup: Option<&'a Element>,
}

impl<'a> Blocks<'a> {
    pub fn find(blocks: &'a [Element], source: &str) -> Blocks<'a> {
        let mut result = Blocks { normal: None, setup: None };
        for block in blocks.iter().filter(|block| block.tag.text(source) == "script") {
            if block.attribute(source, "setup").is_some() {
                result.setup = Some(block);
            } else {
                result.normal = Some(block);
            }
        }
        result
    }

    /// The language of the scripts; empty without any.
    pub fn lang<'s>(&self, source: &'s str) -> &'s str {
        self.setup.or(self.normal).map_or("", |script| script.value(source, "lang").unwrap_or("js"))
    }

    pub fn generic(&self, source: &str) -> Option<Span> {
        let generic = self.setup?.attribute(source, "generic")?.value?;
        (!generic.text(source).trim().is_empty()).then_some(generic)
    }
}

type Range = (u32, u32);

#[derive(Default)]
pub struct Script {
    /// Values the template can use.
    bindings: Vec<&'static str>,
    names: FxHashSet<&'static str>,
    /// The names of statements with a `@ts-expect-error` above one. The error can be that nothing uses them.
    expecting: Vec<&'static str>,
    /// Names that the template uses.
    pub used: FxHashSet<String>,
    /// Names of the `components` option.
    pub components: Vec<String>,
    pub edits: Vec<Edit>,
    /// The names in calls of `useTemplateRef` without a type argument, and where that goes.
    pub template_refs: Vec<(&'static str, u32)>,
    /// Variables of the statements with these calls, which are no components.
    pub ref_variables: Vec<&'static str>,
    /// What the `<style module>` blocks add to the names of the template, with the types.
    pub style_modules: Vec<(String, String)>,
    /// The type of the `filters` option of version 2.
    pub filters: Option<String>,
    file: Option<P<SourceFile>>,
    has_setup: bool,
    has_options: bool,
    /// Whether the component is a class.
    is_class: bool,
    is_generic: bool,
    /// The imports of the setup script.
    imports: Vec<P<Node>>,
    /// Arguments of macros, moved out of the calls to where the component's type can use them.
    moved: Vec<Piece>,
    /// The type of the properties as others pass them.
    props: Vec<String>,
    /// The type of the properties as the component sees them.
    own_props: Option<String>,
    emits: Vec<String>,
    slots: Option<String>,
    exposed: Option<String>,
}

impl Script {
    pub fn analyze(
        file: P<SourceFile>,
        code: &Code,
        normal: Option<Range>,
        setup: Option<Range>,
        is_generic: bool,
    ) -> Script {
        let mut script = Script {
            file: Some(file),
            has_setup: setup.is_some(),
            is_generic,
            ..Default::default()
        };
        let within = |range: Option<Range>, node: P<Node>| {
            let start = get_token_pos_of_node(node, file, false);
            range.is_some_and(|(from, to)| start >= from && start < to)
        };
        let has_template_refs = code.text.contains("useTemplateRef");
        for &statement in file.statements().nodes() {
            if within(setup, statement) {
                script.declare(statement);
                script.macros(statement, code);
                if has_template_refs && script.find_template_refs(statement) {
                    declared_names(statement, &mut |name| script.ref_variables.push(name.text()));
                }
                if statement.kind() == Kind::ImportDeclaration {
                    script.imports.push(statement);
                }
            } else if within(normal, statement) {
                if script.has_setup {
                    script.declare(statement);
                }
                if statement.kind() == Kind::ExportAssignment {
                    script.default_export(statement, code);
                } else if statement.kind() == Kind::ClassDeclaration {
                    script.default_class(statement, code);
                }
            }
        }
        script.names = script.bindings.iter().copied().collect();
        script
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    fn start(&self, node: P<Node>) -> u32 {
        get_token_pos_of_node(node, self.file.unwrap(), false)
    }

    fn text<'c>(&self, node: P<Node>, code: &'c Code) -> &'c str {
        let end = node.end().source_offset().unwrap_or_default();
        &code.text[self.start(node) as usize..end as usize]
    }

    fn insert(&mut self, at: u32, text: String) {
        self.edits.push(Edit { start: at, end: at, pieces: vec![Piece::Text(text)] });
    }

    /// Moves a node to a declaration of its own, which starts with `open`, and leaves `name` in its place.
    fn move_out(&mut self, node: P<Node>, code: &Code, name: &str, open: &str, close: &str) {
        let (start, end) = (self.start(node), node.end().source_offset().unwrap_or_default());
        self.moved.push(Piece::Text(open.to_string()));
        let text = code.text[start as usize..end as usize].to_string();
        self.moved.push(match code.source_of(start, end) {
            Some((span, features)) => {
                Piece::Source { text, span, kind: MapKind::VERBATIM, features }
            }
            None => Piece::Text(text),
        });
        self.moved.push(Piece::Text(close.to_string()));
        self.edits.push(Edit { start, end, pieces: vec![Piece::Text(name.to_string())] });
    }

    fn declare(&mut self, statement: P<Node>) {
        let mut names = Vec::new();
        declared_names(statement, &mut |name| names.push(name));
        // If nothing uses any of the names, the error is where they start.
        if names.iter().chain([&statement]).any(|&node| self.expects_error(node)) {
            self.expecting.extend(names.iter().map(|name| name.text()));
        }
        self.bindings.extend(names.iter().map(|name| name.text()));
    }

    fn expects_error(&self, node: P<Node>) -> bool {
        let before = &self.file.unwrap().text()[..self.start(node) as usize];
        // TypeScript looks past other comments and empty lines.
        let lines = before.rsplit('\n').skip(1).map(str::trim_start);
        lines
            .take_while(|line| line.is_empty() || line.starts_with("//") || line.starts_with("/*"))
            .any(|line| line.contains("@ts-expect-error"))
    }

    /// Whether the node has a call of `useTemplateRef`, outside of its functions.
    fn find_template_refs(&mut self, node: P<Node>) -> bool {
        if ast::is_function_like(node) {
            return false;
        }
        let mut is_found = false;
        if node.kind() == Kind::CallExpression
            && let Some(callee) = node.expression()
            && callee.kind() == Kind::Identifier
            && callee.text() == "useTemplateRef"
        {
            is_found = true;
            let end = callee.end().source_offset().unwrap_or_default();
            if node.type_arguments().is_empty()
                && let Some(name) = node.arguments().first()
                && name.kind() == Kind::StringLiteral
                // A macro's argument has moved.
                && !self.edits.iter().any(|edit| edit.start <= end && end < edit.end)
            {
                self.template_refs.push((name.text(), end));
            }
        }
        node.for_each_child(&mut |child| {
            is_found |= self.find_template_refs(child);
            false
        });
        is_found
    }

    /// `export default { ... }` of a component without `<script setup>`.
    fn default_export(&mut self, statement: P<Node>, code: &Code) {
        let Some(expression) = statement.expression() else {
            return;
        };
        self.has_options = true;
        let is_object = expression.kind() == Kind::ObjectLiteralExpression;
        let options = if is_object {
            Some(expression)
        } else {
            (expression.kind() == Kind::CallExpression)
                .then(|| expression.arguments().first().copied())
                .flatten()
                .filter(|argument| argument.kind() == Kind::ObjectLiteralExpression)
        };
        if let Some(options) = options {
            self.component_names(options);
            self.own_filters(options, code);
        }
        let open = if is_object { "({} as __VLS_Define)(" } else { "(" };
        let end = expression.end().source_offset().unwrap_or_default();
        self.edits.push(Edit {
            start: self.start(statement),
            end: self.start(expression),
            pieces: vec![Piece::Text(format!("const __VLS_options = {open}"))],
        });
        self.insert(end, ")".to_string());
    }

    /// `@Component export default class extends Vue { ... }` of version 2.
    fn default_class(&mut self, class: P<Node>, code: &Code) {
        let modifiers = class.modifier_nodes();
        let find = |kind| modifiers.iter().copied().find(|modifier| modifier.kind() == kind);
        let (Some(export), Some(default)) = (find(Kind::ExportKeyword), find(Kind::DefaultKeyword))
        else {
            return;
        };
        self.has_options = true;
        self.is_class = true;
        let end = |node: P<Node>| node.end().source_offset().unwrap_or_default();
        self.edits.push(Edit { start: self.start(export), end: end(default), pieces: Vec::new() });
        let name = class.name().map(|name| name.text().to_string());
        if name.is_none() {
            let rest = &code.text[end(default) as usize..end(class) as usize];
            let keyword = rest.find("class").unwrap_or_default() + "class".len();
            self.insert(end(default) + keyword as u32, " __VLS_Class".to_string());
        }
        let name = name.unwrap_or_else(|| "__VLS_Class".to_string());
        self.insert(end(class), format!("\nconst __VLS_options = {name};\n"));
        for modifier in modifiers.iter().filter(|modifier| modifier.kind() == Kind::Decorator) {
            let call = modifier.as_decorator().expression;
            let options = (call.kind() == Kind::CallExpression)
                .then(|| call.arguments().first().copied())
                .flatten()
                .filter(|options| options.kind() == Kind::ObjectLiteralExpression);
            if let Some(options) = options {
                self.component_names(options);
                self.own_filters(options, code);
            }
        }
        // The template is a part of the class: it uses what is private.
        for modifier in class.members().iter().flat_map(|member| member.modifier_nodes()) {
            if matches!(modifier.kind(), Kind::PrivateKeyword | Kind::ProtectedKeyword) {
                self.edits.push(Edit {
                    start: self.start(*modifier),
                    end: end(*modifier),
                    pieces: vec![Piece::Text("public".to_string())],
                });
            }
        }
    }

    /// Moves the `filters` out of the options, whose type does not have them.
    fn own_filters(&mut self, options: P<Node>, code: &Code) {
        let filters = options.properties().iter().find_map(|property| {
            let is_filters = property.kind() == Kind::PropertyAssignment
                && property.name().is_some_and(|name| {
                    name.kind() == Kind::Identifier && name.text() == "filters"
                });
            is_filters.then(|| property.initializer()).flatten()
        });
        if let Some(filters) = filters {
            self.move_out(filters, code, "__VLS_ownFilters", "const __VLS_ownFilters = (", ");\n");
            self.filters = Some("typeof __VLS_ownFilters".to_string());
        }
    }

    fn component_names(&mut self, options: P<Node>) {
        for &property in options.properties() {
            if property.kind() != Kind::PropertyAssignment
                || property.name().and_then(ast::try_get_text_of_property_name).as_deref()
                    != Some("components")
            {
                continue;
            }
            let Some(list) = property
                .initializer()
                .filter(|value| value.kind() == Kind::ObjectLiteralExpression)
            else {
                continue;
            };
            for &component in list.properties() {
                // `{ Name }`: the name is the variable's, too.
                if component.kind() == Kind::ShorthandPropertyAssignment
                    && let Some(name) = component.name()
                {
                    self.components.push(name.text().to_string());
                }
            }
        }
    }

    /// `defineProps` and the like, at the top level of `<script setup>`.
    fn macros(&mut self, statement: P<Node>, code: &Code) {
        match statement.kind() {
            Kind::ExpressionStatement => {
                if let Some(call) = statement.expression() {
                    self.compiler_macro(statement, call, None, code);
                }
            }
            Kind::VariableStatement => {
                let list = statement.as_variable_statement().declaration_list;
                for declaration in list.as_variable_declaration_list().declarations.nodes() {
                    if let Some(call) = declaration.initializer() {
                        self.compiler_macro(statement, call, declaration.name(), code);
                    }
                }
            }
            _ => {}
        }
    }

    fn compiler_macro(
        &mut self,
        statement: P<Node>,
        call: P<Node>,
        name: Option<P<Node>>,
        code: &Code,
    ) {
        if call.kind() != Kind::CallExpression {
            return;
        }
        let Some(callee) = call.expression().filter(|callee| callee.kind() == Kind::Identifier)
        else {
            return;
        };
        let type_argument =
            call.type_arguments().first().map(|&argument| self.text(argument, code).to_string());
        let argument = call.arguments().first().copied();
        let variable =
            name.filter(|name| name.kind() == Kind::Identifier).map(|name| name.text().to_string());
        match callee.text() {
            "withDefaults" => {
                if let Some(inner) = argument {
                    self.compiler_macro(statement, inner, name, code);
                }
            }
            "defineProps" => {
                if let Some(&argument) = call.type_arguments().first() {
                    self.move_out(
                        argument,
                        code,
                        "__VLS_OwnProps",
                        "type __VLS_OwnProps = ",
                        ";\n",
                    );
                    self.props.push("__VLS_OwnProps".to_string());
                } else if let Some(argument) = argument {
                    if argument.kind() == Kind::ArrayLiteralExpression {
                        let options = self.text(argument, code).to_string();
                        self.insert(
                            self.start(statement),
                            format!("const __VLS_propNames = ({options}) as const;\n"),
                        );
                        self.props
                            .push("{ [K in (typeof __VLS_propNames)[number]]?: any }".to_string());
                    } else {
                        let (open, options) = if argument.kind() == Kind::ObjectLiteralExpression {
                            (
                                "const __VLS_propOptions = __VLS_declared(",
                                "__VLS_PublicOptions<typeof __VLS_propOptions>",
                            )
                        } else {
                            ("const __VLS_propOptions = (", "typeof __VLS_propOptions")
                        };
                        self.move_out(argument, code, "__VLS_propOptions", open, ");\n");
                        self.props
                            .push(format!("import(\"vue\").ExtractPublicPropTypes<{options}>"));
                    }
                }
                if name.is_none() {
                    self.insert(self.start(statement), "const __VLS_props = ".to_string());
                }
                if name.is_none() || variable.is_some() {
                    let variable = variable.unwrap_or_else(|| "__VLS_props".to_string());
                    self.own_props = Some(format!("typeof {variable}"));
                }
            }
            "defineEmits" => {
                self.used.extend(variable);
                if let Some(&argument) = call.type_arguments().first() {
                    let emits = self.emits_of(argument, code);
                    self.emits.push(emits);
                } else if let Some(argument) = argument {
                    let options = self.text(argument, code);
                    if argument.kind() == Kind::ArrayLiteralExpression {
                        // The names can be constants. A `@ts-expect-error` above the statement stays there.
                        let text = format!("\n;const __VLS_emitNames = ({options}) as const;\n");
                        self.insert(statement.end().source_offset().unwrap_or_default(), text);
                        self.emits.push(
                            "{ [K in (typeof __VLS_emitNames)[number]]: (...args: any[]) => any }"
                                .to_string(),
                        );
                    } else {
                        let text = format!("const __VLS_emitOptions = ({options});\n");
                        self.insert(self.start(statement), text);
                        self.emits.push("typeof __VLS_emitOptions".to_string());
                    }
                }
            }
            "defineModel" => {
                let model = argument
                    .filter(|argument| argument.kind() == Kind::StringLiteral)
                    .map_or("modelValue", |argument| argument.text());
                let value = match (&type_argument, &variable) {
                    (Some(argument), _) => argument.clone(),
                    (None, Some(variable)) => match default_kind(call) {
                        Some(kind) => kind.to_string(),
                        None => format!("(typeof {variable})[\"value\"]"),
                    },
                    (None, None) => "any".to_string(),
                };
                let is_required = self.text(call, code).contains("required: true");
                let optional = if is_required { "" } else { "?" };
                self.props.push(format!("{{ {}{optional}: {value} }}", property_key(model)));
                let event = quoted(&format!("update:{model}"));
                self.emits.push(format!("{{ {event}: (value: {value}) => any }}"));
            }
            "defineSlots" => {
                self.slots = type_argument;
                self.used.extend(variable);
            }
            "defineExpose" => {
                if let Some(argument) = argument {
                    let options = self.text(argument, code).to_string();
                    let text = format!("const __VLS_exposed = ({options});\n");
                    self.insert(self.start(statement), text);
                    self.exposed =
                        Some("import(\"vue\").ShallowUnwrapRef<typeof __VLS_exposed>".to_string());
                }
            }
            _ => {}
        }
    }

    /// The type argument of `defineEmits` as an object of validators, the form with the most uses in Vue's types.
    fn emits_of(&self, argument: P<Node>, code: &Code) -> String {
        if argument.kind() != Kind::TypeLiteral {
            return format!("__VLS_EmitsOf<{}>", self.text(argument, code));
        }
        let mut entries = Vec::new();
        let mut has_calls = false;
        for &member in argument.members() {
            if member.kind() != Kind::CallSignature {
                continue;
            }
            has_calls = true;
            let Some((&event, rest)) = member.parameters().split_first() else {
                continue;
            };
            let Some(kind) = event.type_node() else {
                continue;
            };
            let rest: Vec<&str> = rest.iter().map(|&p| self.text(p, code)).collect();
            // `(e: 'a' | 'b', id: number): void`
            for name in self.text(kind, code).split('|') {
                let name = name.trim().trim_matches(['\'', '"']);
                if !name.is_empty() {
                    entries.push(format!("{}: ({}) => any", quoted(name), rest.join(", ")));
                }
            }
        }
        if has_calls {
            format!("{{ {} }}", entries.join("; "))
        } else {
            format!("__VLS_EmitsOf<{}>", self.text(argument, code))
        }
    }

    /// The types and the export that describe the component.
    pub fn declarations(&self) -> Vec<Piece> {
        let join = |types: &[String]| {
            if types.is_empty() {
                "{}".to_string()
            } else {
                types.iter().map(|t| format!("({t})")).collect::<Vec<_>>().join(" & ")
            }
        };
        let mut text = String::new();
        let slots =
            self.slots.clone().unwrap_or_else(|| "ReturnType<typeof __VLS_template>".to_string());
        if self.has_options && !self.has_setup {
            text.push_str("type __VLS_Component = typeof __VLS_options;\n");
            text.push_str("type __VLS_Context = InstanceType<typeof __VLS_options>;\n");
        } else {
            let _ = writeln!(text, "type __VLS_Props = {};", join(&self.props));
            let _ = writeln!(text, "type __VLS_Emits = {};", join(&self.emits));
            text.push_str("type __VLS_Setup = {");
            // The properties' object has nothing to unwrap, and with type parameters TypeScript could not tell.
            let props = self.own_props.as_deref().unwrap_or("{}");
            let object = props.strip_prefix("typeof ").unwrap_or_default();
            for name in self.names_in_order().iter().filter(|name| **name != object) {
                // `typeof` would be a use.
                if self.expecting.contains(name) && !self.used.contains(*name) {
                    let _ = write!(text, " {name}: any;");
                } else {
                    let _ = write!(text, " {name}: typeof {name};");
                }
            }
            text.push_str(" };\n");
            text.push_str("type __VLS_Self = __VLS_Instance<__VLS_Props, __VLS_Emits>;\n");
            let _ = writeln!(
                text,
                "type __VLS_Context = import(\"vue\").ShallowUnwrapRef<__VLS_Setup> & {props} & __VLS_Self{};",
                if self.has(object) {
                    format!(" & {{ {object}: {props} }}")
                } else {
                    String::new()
                }
            );
            let _ = writeln!(
                text,
                "type __VLS_Component = new (...args: any[]) => __VLS_Self & {};",
                self.exposed.as_deref().unwrap_or("{}")
            );
        }
        text.push_str("type __VLS_Names = __VLS_Context & {");
        // The other names a template can use; `GLOBALS` that are not in the context are left as they are written.
        for name in super::GLOBALS
            .split_ascii_whitespace()
            .filter(|name| !matches!(*name, "undefined" | "arguments" | "Intl") && !self.has(name))
        {
            let _ = write!(text, " {name}: typeof {name};");
        }
        text.push_str(" }");
        for (name, classes) in self.style_modules.iter().filter(|(name, _)| !self.has(name)) {
            let _ = write!(text, " & {{ {}: {classes} }}", property_key(name));
        }
        text.push_str(";\n");
        let _ = writeln!(
            text,
            "type __VLS_Public = InstanceType<__VLS_Component> & {{ $slots: {slots} }};"
        );
        if self.is_generic {
            let mut pieces = self.moved.clone();
            pieces.push(Piece::Text(text));
            return pieces;
        }
        text.push_str("declare const ");
        let mut pieces = self.moved.clone();
        pieces.extend([
            Piece::Text(text),
            export_name(),
            Piece::Text(
                ": __VLS_Component & (new (...args: any[]) => __VLS_Public);\n".to_string(),
            ),
            // Other modules use a class as a type, too: `this.$refs.list as List`.
            if self.is_class { export_with_type() } else { export() },
            Piece::Text("\n".to_string()),
        ]);
        pieces
    }

    /// What goes before and after the setup of a generic component: its types can depend on the parameters, so all
    /// of it moves into a function that has them, except for the imports.
    pub fn generic_wrapper(
        &mut self,
        source: &str,
        generic: Span,
        code: &Code,
    ) -> (Vec<Piece>, Vec<Piece>) {
        let mut start = Vec::new();
        for import in std::mem::take(&mut self.imports) {
            let (from, to) = (self.start(import), import.end().source_offset().unwrap_or_default());
            if let Some((span, features)) = code.source_of(from, to) {
                start.push(Piece::Source {
                    text: span.text(source).to_string(),
                    span,
                    kind: MapKind::VERBATIM,
                    features,
                });
                start.push(Piece::Text(";\n".to_string()));
                self.edits.push(Edit { start: from, end: to, pieces: Vec::new() });
            }
        }
        start.push(Piece::Text("const ".to_string()));
        start.push(export_name());
        start.push(Piece::Text(" = <".to_string()));
        let text = generic.text(source).trim_end().trim_end_matches(',');
        start.push(Piece::Source {
            text: text.to_string(),
            span: Span { start: generic.start, end: generic.start + text.len() as u32 },
            kind: MapKind::VERBATIM,
            features: Feature::All,
        });
        start.push(Piece::Text(
            ",>(__VLS_properties: typeof __VLS_setup[\"props\"], __VLS_context?: any, __VLS_expose?: any, __VLS_setup = (() => {\n"
                .to_string(),
        ));
        let end = "return {} as { props: __VLS_Props & __VLS_PublicProps & \
                   import(\"vue\").EmitsToProps<__VLS_Emits> & Record<string, unknown>; \
                   instance: __VLS_Public };\n})()) => ({} as import(\"vue\").VNode & { __ctx?: any } & typeof __VLS_setup[\"instance\"]);\n";
        (start, vec![Piece::Text(end.to_string()), export(), Piece::Text("\n".to_string())])
    }

    fn names_in_order(&self) -> Vec<&'static str> {
        let mut seen = FxHashSet::default();
        self.bindings.iter().copied().filter(|&name| seen.insert(name)).collect()
    }
}

/// The type of others that a `defineModel` with only a default takes: TypeScript infers `false` for `default: false`.
fn default_kind(call: P<Node>) -> Option<&'static str> {
    let options = call
        .arguments()
        .iter()
        .find(|argument| argument.kind() == Kind::ObjectLiteralExpression)?;
    let find = |wanted: &str| {
        options.properties().iter().find(|property| {
            property.name().is_some_and(|name| {
                matches!(name.kind(), Kind::Identifier | Kind::StringLiteral)
                    && name.text() == wanted
            })
        })
    };
    if find("type").is_some() {
        return None;
    }
    let default = find("default")?;
    if default.kind() != Kind::PropertyAssignment {
        return None;
    }
    match default.initializer()?.kind() {
        Kind::TrueKeyword | Kind::FalseKeyword => Some("boolean"),
        Kind::StringLiteral => Some("string"),
        Kind::NumericLiteral => Some("number"),
        _ => None,
    }
}
